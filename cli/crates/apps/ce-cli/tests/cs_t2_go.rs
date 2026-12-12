//! Tier-2 Go language, web framework, egress, database, and policy-graph regression tests.
//!
//! Ported from:
//! - `GoWebFrameworksTests.cs` (14 tests)
//! - `GoEgressAndDatabaseTests.cs` (10 tests)
//! - `GoPolicyGraphRegressionTests.cs` (2 tests)
//! Total: 26 tests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use ce_analysis::AnalysisService;
use ce_http_server::routes::ServerContext;
use ce_http_server::views::build_view_graph_dto;
use ce_indexing::{IndexOptions, IndexStats, IndexerV2, SemanticsRegistry};
use ce_ontology::{DiagramFormat, DiagramType};
use ce_parser_common::CommonPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_server::handlers_extended::{check_structural_anomalies, get_service_contracts};
use ce_storage::GraphStore;
use serde_json::Value;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&GoPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_t2_go_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        let db = root.join(".ce_test_graph.db");
        Self { root, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture");
    }

    fn scan(&self) -> GraphStore {
        self.scan_opts(true)
    }

    fn scan_opts(&self, clear: bool) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = clear;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }

    fn scan_report(&self, clear: bool) -> IndexStats {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = clear;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()))
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn str_cell(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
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

fn endpoints_triples(store: &GraphStore) -> Vec<(String, String, String)> {
    query_triples(
        store,
        "MATCH (e:Endpoint) RETURN e.name, coalesce(e.http_method, ''), coalesce(e.route, '')",
    )
}

fn sample_projects_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/SampleProjects")
        .canonicalize()
        .expect("resolve SampleProjects root")
}

// =============================================================================
// 1. GoWebFrameworksTests.cs (14 tests)
// =============================================================================

#[test]
fn gin_routes_and_groups_extracts_endpoints_and_handlers() {
    let ws = TempWorkspace::new("gin");
    ws.write(
        "main.go",
        r#"package main

import "github.com/gin-gonic/gin"

func getOrders(c *gin.Context) {}
func createOrder(c *gin.Context) {}
func deleteItem(c *gin.Context) {}

func setupRouter() {
    r := gin.Default()
    r.GET("/orders", getOrders)

    v1 := r.Group("/api/v1")
    v1.POST("/orders", createOrder)

    api := r.Group("/api")
    sub := api.Group("/v2")
    sub.DELETE("/items/:id", deleteItem)
}
"#,
    );

    let store = ws.scan();
    let eps = endpoints_triples(&store);
    assert_eq!(eps.len(), 3, "expected 3 Gin endpoints, got {eps:?}");
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "GET:/orders" && m == "GET" && r == "/orders"),
        "missing GET:/orders in {eps:?}"
    );
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "POST:/api/v1/orders" && m == "POST" && r == "/api/v1/orders"),
        "missing POST:/api/v1/orders in {eps:?}"
    );
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "DELETE:/api/v2/items/:id" && m == "DELETE" && r == "/api/v2/items/:id"),
        "missing DELETE:/api/v2/items/:id in {eps:?}"
    );
}

#[test]
fn fiber_routes_and_groups_extracts_endpoints() {
    let ws = TempWorkspace::new("fiber");
    ws.write(
        "main.go",
        r#"package main

import "github.com/gofiber/fiber/v2"

func handleHealth(c *fiber.Ctx) error { return nil }
func handleUsers(c *fiber.Ctx) error { return nil }
func handleUpdate(c *fiber.Ctx) error { return nil }

func setupApp() {
    app := fiber.New()
    app.Get("/health", handleHealth)

    api := app.Group("/api/v1")
    api.Post("/users", handleUsers)

    app.Add("PUT", "/orders/:id", handleUpdate)
}
"#,
    );

    let store = ws.scan();
    let eps = endpoints_triples(&store);
    assert_eq!(eps.len(), 3, "expected 3 Fiber endpoints, got {eps:?}");
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "GET:/health" && m == "GET" && r == "/health"),
        "missing GET:/health in {eps:?}"
    );
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "POST:/api/v1/users" && m == "POST" && r == "/api/v1/users"),
        "missing POST:/api/v1/users in {eps:?}"
    );
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "PUT:/orders/:id" && m == "PUT" && r == "/orders/:id"),
        "missing PUT:/orders/:id in {eps:?}"
    );
}

#[test]
fn fiber_package_const_route_prefix_same_file_resolves_full_path() {
    let ws = TempWorkspace::new("fiber_const");
    ws.write(
        "handlers/resolver.go",
        r#"package handlers

import "github.com/gofiber/fiber/v2"

const (
	apiPrefix  = "api"
	apiVersion = "v1"
	pathPrefix = apiPrefix + "/" + apiVersion
)

func handleZones(c *fiber.Ctx) error { return nil }
func handleUsers(c *fiber.Ctx) error { return nil }

func initRoutes(app *fiber.App) {
	app.Post(pathPrefix+"/objects/zones/list", handleZones)
	app.Get(pathPrefix+"/objects/users", handleUsers)
}
"#,
    );

    let store = ws.scan();
    let eps = endpoints_triples(&store);
    assert_eq!(eps.len(), 2, "expected 2 Fiber endpoints, got {eps:?}");
    assert!(
        eps.iter().any(|(n, m, r)| n == "POST:/api/v1/objects/zones/list"
            && m == "POST"
            && r == "/api/v1/objects/zones/list"),
        "missing POST:/api/v1/objects/zones/list in {eps:?}"
    );
    assert!(
        eps.iter().any(|(n, m, r)| n == "GET:/api/v1/objects/users"
            && m == "GET"
            && r == "/api/v1/objects/users"),
        "missing GET:/api/v1/objects/users in {eps:?}"
    );
}

#[test]
fn fiber_package_const_route_prefix_cross_file_resolves_full_path() {
    let ws = TempWorkspace::new("fiber_const_x");
    ws.write(
        "handlers/consts.go",
        r#"package handlers

const (
	apiPrefix  = "api"
	apiVersion = "v1"
	pathPrefix = apiPrefix + "/" + apiVersion
)
"#,
    );
    ws.write(
        "handlers/resolver.go",
        r#"package handlers

import "github.com/gofiber/fiber/v2"

func handleZones(c *fiber.Ctx) error { return nil }

func initRoutes(app *fiber.App) {
	app.Post(pathPrefix+"/objects/zones/list", handleZones)
}
"#,
    );

    let store = ws.scan();
    let eps = endpoints_triples(&store);
    assert_eq!(eps.len(), 1, "expected 1 Fiber endpoint, got {eps:?}");
    assert!(
        eps.iter().any(|(n, m, r)| n == "POST:/api/v1/objects/zones/list"
            && m == "POST"
            && r == "/api/v1/objects/zones/list"),
        "missing POST:/api/v1/objects/zones/list in {eps:?}"
    );
}

#[test]
fn fiber_chained_receiver_with_package_const_resolves_full_path() {
    let ws = TempWorkspace::new("fiber_chain");
    ws.write(
        "rest/handlers/resolver.go",
        r#"package handlers

import "github.com/gofiber/fiber/v2"

const (
	APIPrefix  = "ota-ssh/api"
	APIVersion = "v1"
	pathPrefix = APIPrefix + "/" + APIVersion
)

type Server interface {
	Router() Router
}

type Router interface {
	Fiber() *fiber.App
}

type Resolver struct {
	server Server
}

func (r *Resolver) prepareUpload(c *fiber.Ctx) error { return nil }

func (r *Resolver) initRoutes() {
	r.server.Router().Fiber().Post(pathPrefix+"/uploads", r.prepareUpload)
}
"#,
    );

    let store = ws.scan();
    let eps = endpoints_triples(&store);
    assert_eq!(eps.len(), 1, "expected 1 Fiber endpoint, got {eps:?}");
    assert!(
        eps.iter().any(|(n, m, r)| n == "POST:/ota-ssh/api/v1/uploads"
            && m == "POST"
            && r == "/ota-ssh/api/v1/uploads"),
        "missing POST:/ota-ssh/api/v1/uploads in {eps:?}"
    );
}

#[test]
fn echo_routes_and_groups_extracts_endpoints() {
    let ws = TempWorkspace::new("echo");
    ws.write(
        "main.go",
        r#"package main

import "github.com/labstack/echo/v4"

func handleRoot(c echo.Context) error { return nil }
func handleItems(c echo.Context) error { return nil }
func handlePatch(c echo.Context) error { return nil }

func setupEcho() {
    e := echo.New()
    e.GET("/", handleRoot)

    v1 := e.Group("/api/v1")
    v1.GET("/items", handleItems)

    e.Add("PATCH", "/users/:id", handlePatch)
}
"#,
    );

    let store = ws.scan();
    let eps = endpoints_triples(&store);
    assert_eq!(eps.len(), 3, "expected 3 Echo endpoints, got {eps:?}");
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "GET:/" && m == "GET" && r == "/"),
        "missing GET:/ in {eps:?}"
    );
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "GET:/api/v1/items" && m == "GET" && r == "/api/v1/items"),
        "missing GET:/api/v1/items in {eps:?}"
    );
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "PATCH:/users/:id" && m == "PATCH" && r == "/users/:id"),
        "missing PATCH:/users/:id in {eps:?}"
    );
}

#[test]
fn sample_projects_go_services_extract_all_endpoints() {
    let samples = sample_projects_root();
    let env = &*ENV;

    let check = |sub: &str, expected: &[&str]| {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let db = std::env::temp_dir().join(format!("ce2_t2_go_sp_{sub}_{}_{}.db", std::process::id(), id));
        let dir = samples.join("go").join(sub);
        assert!(dir.is_dir(), "missing sample project {}", dir.display());
        let mut opts = IndexOptions::new(&dir, &db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", dir.display()));
        let store = GraphStore::open_read_only(&db).expect("open db");
        let names = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
        drop(store);
        for suf in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suf}", db.display()));
        }
        for exp in expected {
            assert!(
                names.iter().any(|n| n == exp),
                "{sub}: missing expected endpoint '{exp}'; got {names:?}"
            );
        }
    };

    check("gin-service", &["GET:/api/v1/orders", "POST:/api/v1/orders"]);
    check("fiber-service", &["GET:/health", "GET:/api/v1/users"]);
    check("echo-service", &["GET:/", "GET:/api/v1/items"]);
}

#[test]
fn chi_routes_and_groups_extracts_endpoints_and_handlers() {
    let ws = TempWorkspace::new("chi");
    ws.write(
        "main.go",
        r#"package main

import (
	"net/http"
	"github.com/go-chi/chi/v5"
)

func getWorkouts(w http.ResponseWriter, r *http.Request) {}
func createWorkout(w http.ResponseWriter, r *http.Request) {}
func cancelWorkout(w http.ResponseWriter, r *http.Request) {}

func setupRouter() {
	r := chi.NewRouter()
	r.Get("/workouts", getWorkouts)

	r.Route("/api/v1", func(r chi.Router) {
		r.Post("/workouts", createWorkout)
		r.Delete("/workouts/{id}", cancelWorkout)
	})
}
"#,
    );

    let store = ws.scan();
    let eps = endpoints_triples(&store);
    assert_eq!(eps.len(), 3, "expected 3 Chi endpoints, got {eps:?}");
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "GET:/workouts" && m == "GET" && r == "/workouts"),
        "missing GET:/workouts in {eps:?}"
    );
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "POST:/api/v1/workouts" && m == "POST" && r == "/api/v1/workouts"),
        "missing POST:/api/v1/workouts in {eps:?}"
    );
    assert!(
        eps.iter()
            .any(|(n, m, r)| n == "DELETE:/api/v1/workouts/*" && m == "DELETE" && r == "/api/v1/workouts/*"),
        "missing DELETE:/api/v1/workouts/* in {eps:?}"
    );
}

#[test]
fn grpc_gateway_routes_and_patterns_extracts_rest_endpoints_and_calls_grpc() {
    let ws = TempWorkspace::new("grpc_gw");
    ws.write(
        "service.pb.gw.go",
        r#"package service

import (
	"context"
	"net/http"
	"github.com/grpc-ecosystem/grpc-gateway/runtime"
	"google.golang.org/grpc"
)

type ItemServiceClient interface{}

func RegisterItemServiceHandlerClient(ctx context.Context, mux *runtime.ServeMux, client ItemServiceClient) error {
	mux.Handle("GET", pattern_ItemService_GetItem_0, func(w http.ResponseWriter, req *http.Request, pathParams map[string]string) {})
	mux.Handle("POST", pattern_ItemService_CreateItem_0, func(w http.ResponseWriter, req *http.Request, pathParams map[string]string) {})
	return nil
}

var (
	pattern_ItemService_GetItem_0 = runtime.MustPattern(runtime.NewPattern(1, []int{2, 0, 2, 1, 1, 0, 4, 1, 5, 2}, []string{"api", "items", "id"}, "", runtime.AssumeColonVerbOpt(true)))
	pattern_ItemService_CreateItem_0 = runtime.MustPattern(runtime.NewPattern(1, []int{2, 0, 2, 1}, []string{"api", "items"}, "", runtime.AssumeColonVerbOpt(true)))
)
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN e.name, coalesce(e.protocol, '')",
    );
    assert_eq!(eps.len(), 2, "expected 2 gRPC-Gateway endpoints, got {eps:?}");
    assert!(
        eps.iter()
            .any(|(n, p)| n == "GET:/api/items/{id}" && p.eq_ignore_ascii_case("REST")),
        "missing GET:/api/items/{{id}} REST in {eps:?}"
    );
    assert!(
        eps.iter().any(|(n, _)| n == "POST:/api/items"),
        "missing POST:/api/items in {eps:?}"
    );

    let calls = query_strings(
        &store,
        "MATCH ()-[:CALLS|SERVICE_CALL]->(t) RETURN t.name",
    );
    assert!(
        calls.iter().any(|c| c == "RPC:/ItemService/GetItem"),
        "missing CALLS/SERVICE_CALL to RPC:/ItemService/GetItem; got {calls:?}"
    );
    assert!(
        calls.iter().any(|c| c == "RPC:/ItemService/CreateItem"),
        "missing CALLS/SERVICE_CALL to RPC:/ItemService/CreateItem; got {calls:?}"
    );
}

#[test]
fn grpc_streaming_and_query_signatures_extracts_endpoints() {
    let ws = TempWorkspace::new("grpc_stream");
    ws.write(
        "server.go",
        r#"package repository

import (
	"context"
	"google.golang.org/grpc"
)

type Service struct{}

type Query struct{}
type AppResponse struct{}

type RepoService_StreamFilesServer interface {
	grpc.ServerStream
}

func (s *Service) WatchItems(q *Query, stream RepoService_StreamFilesServer) error {
	return nil
}

func (s *Service) GetDetails(ctx context.Context, q *Query) (*AppResponse, error) {
	return nil, nil
}
"#,
    );

    let store = ws.scan();
    let eps = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    assert_eq!(eps.len(), 2, "expected 2 gRPC endpoints, got {eps:?}");
    assert!(
        eps.iter().any(|n| n == "RPC:/RepoService/WatchItems"),
        "missing RPC:/RepoService/WatchItems in {eps:?}"
    );
    assert!(
        eps.iter().any(|n| n == "RPC:/RepoService/GetDetails"),
        "missing RPC:/RepoService/GetDetails in {eps:?}"
    );
}

#[test]
fn fasthttp_router_extracts_endpoints() {
    let ws = TempWorkspace::new("fasthttp");
    ws.write(
        "main.go",
        r#"package main

import (
	"github.com/buaazp/fasthttprouter"
	"github.com/valyala/fasthttp"
)

func Index(ctx *fasthttp.RequestCtx) {}
func GetOrder(ctx *fasthttp.RequestCtx) {}
func CreateOrder(ctx *fasthttp.RequestCtx) {}

func setupRouter() {
	router := fasthttprouter.New()
	router.GET("/orders/:id", GetOrder)
	router.POST("/orders", CreateOrder)
	router.Handle("DELETE", "/orders/:id", Index)
}
"#,
    );

    let store = ws.scan();
    let eps = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    assert_eq!(eps.len(), 3, "expected 3 fasthttp endpoints, got {eps:?}");
    for exp in ["GET:/orders/:id", "POST:/orders", "DELETE:/orders/:id"] {
        assert!(
            eps.iter().any(|n| n == exp),
            "missing fasthttp endpoint '{exp}' in {eps:?}"
        );
    }
}

#[test]
fn dapr_declarative_endpoints_table_extracts_endpoints() {
    let ws = TempWorkspace::new("dapr_ep");
    ws.write(
        "metadata.go",
        r#"package http

import (
	"net/http"
	"github.com/dapr/dapr/pkg/api/http/endpoints"
)

type api struct {}

func (a *api) onGetMetadata(w http.ResponseWriter, r *http.Request) {}
func (a *api) onSetMetadata(w http.ResponseWriter, r *http.Request) {}

func (a *api) Endpoints() []endpoints.Endpoint {
	return []endpoints.Endpoint{
		{
			Methods: []string{http.MethodGet, http.MethodPost},
			Route:   "metadata",
			Version: 1,
			Handler: a.onGetMetadata,
		},
		{
			Methods: []string{http.MethodPut},
			Route:   "metadata/:key",
			Version: 1,
			Handler: a.onSetMetadata,
		},
	}
}
"#,
    );

    let store = ws.scan();
    let eps = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    assert_eq!(eps.len(), 3, "expected 3 Dapr endpoints, got {eps:?}");
    for exp in [
        "GET:/v1.0/metadata",
        "POST:/v1.0/metadata",
        "PUT:/v1.0/metadata/:key",
    ] {
        assert!(
            eps.iter().any(|n| n == exp),
            "missing Dapr endpoint '{exp}' in {eps:?}"
        );
    }
}

#[test]
fn dapr_grpc_clean_service_names_extracts_normalized_services() {
    let ws = TempWorkspace::new("dapr_grpc");
    ws.write(
        "server.go",
        r#"package internal

import (
	"context"
	"google.golang.org/grpc"
)

type InternalServer interface {
	CallLocal(ctx context.Context, in *internalv1pb.InternalInvokeRequest) (*internalv1pb.InternalInvokeResponse, error)
}

type Server struct{}

func (s *Server) CallLocal(ctx context.Context, in *internalv1pb.InternalInvokeRequest) (*internalv1pb.InternalInvokeResponse, error) {
	return nil, nil
}
"#,
    );

    let store = ws.scan();
    let eps = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    assert_eq!(eps.len(), 1, "expected 1 Dapr gRPC endpoint, got {eps:?}");
    assert_eq!(eps[0], "RPC:/InternalService/CallLocal");
}

#[test]
fn go_receiver_methods_link_to_struct_via_has_method() {
    let ws = TempWorkspace::new("go_recv");
    ws.write(
        "controller.go",
        r#"package main

type ApplicationController struct {
    name string
}

func (ctrl *ApplicationController) Run() {}
func (ctrl *ApplicationController) Stop() {}
"#,
    );

    let store = ws.scan();
    let methods = query_strings(
        &store,
        "MATCH (t:Type {name: 'ApplicationController'})-[:HAS_METHOD]->(f:Function) RETURN f.name",
    );
    assert!(
        methods.iter().any(|m| m == "Run"),
        "expected ApplicationController -[:HAS_METHOD]-> Run; got {methods:?}"
    );
    assert!(
        methods.iter().any(|m| m == "Stop"),
        "expected ApplicationController -[:HAS_METHOD]-> Stop; got {methods:?}"
    );
}

// =============================================================================
// 2. GoEgressAndDatabaseTests.cs (10 tests)
// =============================================================================

#[test]
fn in_house_db_wrapper_standard_sql_client_shape_extracts_uses_db() {
    let ws = TempWorkspace::new("db_wrapper");
    ws.write(
        "store.go",
        r#"package store

import (
	"context"

	"internal.example.com/platform/postgres"
)

type UAVStore struct {
	*postgres.Client
}

func (s *UAVStore) GetEvents(ctx context.Context) error {
	return s.SelectContext(ctx, nil, "SELECT object_id, ts FROM event_feed.uav_zone_events ORDER BY ts DESC", 1)
}

func (s *UAVStore) DeleteEvents(ctx context.Context) error {
	_, err := s.ExecContext(ctx, "DELETE FROM event_feed.uav_zone_events WHERE ts < $1", 1)
	return err
}
"#,
    );

    let store = ws.scan();
    let dbs = query_strings(
        &store,
        "MATCH ()-[:USES_DB]->(d:Database) RETURN d.name",
    );
    assert!(
        !dbs.is_empty(),
        "in-house DB wrappers with the standard database/sql call shape must produce USES_DB"
    );
}

#[test]
fn pgx_queries_and_context_extracts_query_nodes_and_database_references() {
    let ws = TempWorkspace::new("pgx");
    ws.write(
        "main.go",
        r#"package main

import (
	"context"
	"github.com/jackc/pgx/v5/pgxpool"
)

func queryDatabase(ctx context.Context, pool *pgxpool.Pool) {
	_ = pool.QueryRow(ctx, "SELECT id, name, email FROM users WHERE id = $1", 1)
	_, _ = pool.Exec(ctx, "DELETE FROM orders WHERE status = 'cancelled'")
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.len() >= 2,
        "expected >=2 Query nodes for pgx, got {queries:?}"
    );
    assert!(
        queries.iter().any(|q| q.to_ascii_uppercase().contains("SELECT")),
        "missing SELECT query in {queries:?}"
    );
    assert!(
        queries.iter().any(|q| q.to_ascii_uppercase().contains("DELETE")),
        "missing DELETE query in {queries:?}"
    );

    let uses_db = query_strings(&store, "MATCH ()-[:USES_DB]->(d:Database) RETURN lower(d.name)");
    assert!(
        uses_db.iter().any(|d| d.contains("postgres")),
        "expected PostgreSQL Database USES_DB; got {uses_db:?}"
    );

    let reads = query_strings(&store, "MATCH ()-[:READS_FROM]->(t:Table) RETURN lower(t.name)");
    assert!(reads.iter().any(|t| t == "users"), "expected READS_FROM users; got {reads:?}");

    let writes = query_strings(&store, "MATCH ()-[:WRITES_TO]->(t:Table) RETURN lower(t.name)");
    assert!(writes.iter().any(|t| t == "orders"), "expected WRITES_TO orders; got {writes:?}");
}

#[test]
fn resty_egress_calls_extracts_external_services() {
    let ws = TempWorkspace::new("resty");
    ws.write(
        "client.go",
        r#"package main

import (
	"github.com/go-resty/resty/v2"
)

func makeCalls(client *resty.Client) {
	_, _ = client.R().Get("https://api.stripe.com/v1/charges")
	_, _ = client.R().SetHeader("Auth", "Bearer xyz").Post("https://api.github.com/repos")
}
"#,
    );

    let store = ws.scan();
    let svcs = query_strings(&store, "MATCH (e:ExternalService) RETURN lower(e.name)");
    assert!(
        svcs.len() >= 2,
        "expected >=2 ExternalService nodes for Resty, got {svcs:?}"
    );
    assert!(
        svcs.iter().any(|s| s == "api.stripe.com"),
        "expected api.stripe.com in {svcs:?}"
    );
    assert!(
        svcs.iter().any(|s| s == "api.github.com"),
        "expected api.github.com in {svcs:?}"
    );
}

#[test]
fn net_http_egress_calls_extracts_external_services() {
    let ws = TempWorkspace::new("net_http");
    ws.write(
        "http.go",
        r#"package main

import (
	"net/http"
)

func sendRequests() {
	_, _ = http.Get("https://status.example.com/health")
	_, _ = http.NewRequest("POST", "https://auth.company.org/token", nil)
}
"#,
    );

    let store = ws.scan();
    let svcs = query_strings(&store, "MATCH (e:ExternalService) RETURN lower(e.name)");
    assert!(
        svcs.len() >= 2,
        "expected >=2 ExternalService nodes for net/http, got {svcs:?}"
    );
    assert!(
        svcs.iter().any(|s| s.contains("example.com")),
        "expected example.com in {svcs:?}"
    );
    assert!(
        svcs.iter().any(|s| s.contains("company.org")),
        "expected company.org in {svcs:?}"
    );
}

#[test]
fn clickhouse_queries_and_batch_extracts_query_nodes_and_database_references() {
    let ws = TempWorkspace::new("clickhouse");
    ws.write(
        "analytics.go",
        r#"package repository

import (
	"context"
	"github.com/ClickHouse/clickhouse-go/v2"
	"github.com/ClickHouse/clickhouse-go/v2/lib/driver"
)

type Repo struct {
	conn driver.Conn
}

func (r *Repo) Init(ctx context.Context) error {
	_ = r.conn.Exec(ctx, "CREATE TABLE IF NOT EXISTS bundle_placements (id UInt32) ENGINE = MergeTree() ORDER BY id")
	batch, _ := r.conn.PrepareBatch(ctx, "INSERT INTO bundle_snapshots (bundle_id, data) VALUES (?, ?)")
	_ = batch.Send()
	return nil
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.len() >= 2,
        "expected >=2 ClickHouse Query nodes, got {queries:?}"
    );
    assert!(
        queries
            .iter()
            .any(|q| q.to_ascii_uppercase().contains("CREATE TABLE")),
        "missing CREATE TABLE query in {queries:?}"
    );
    assert!(
        queries
            .iter()
            .any(|q| q.to_ascii_uppercase().contains("INSERT INTO")),
        "missing INSERT INTO query in {queries:?}"
    );

    let uses_db = query_strings(&store, "MATCH ()-[:USES_DB]->(d:Database) RETURN lower(d.name)");
    assert!(
        uses_db.iter().any(|d| d.contains("clickhouse")),
        "expected clickhouse USES_DB; got {uses_db:?}"
    );

    let tables = query_strings(&store, "MATCH (t:Table) RETURN lower(t.name)");
    assert!(
        tables.iter().any(|t| t == "bundle_placements"),
        "expected bundle_placements table; got {tables:?}"
    );
    assert!(
        tables.iter().any(|t| t == "bundle_snapshots"),
        "expected bundle_snapshots table; got {tables:?}"
    );
}

#[test]
fn bigquery_queries_and_tables_extracts_query_nodes_and_database_references() {
    let ws = TempWorkspace::new("bigquery");
    ws.write(
        "bq.go",
        r#"package repository

import (
	"context"
	"cloud.google.com/go/bigquery"
)

type BqRepo struct {
	client *bigquery.Client
}

type EventRow struct {
	BundleID uint32 `bigquery:"bundle_id"`
}

func (r *BqRepo) QueryData(ctx context.Context) error {
	q := r.client.Query("SELECT bundle_id, cost FROM tracking.historical_events WHERE bundle_id = 1")
	_, _ = q.Read(ctx)
	table := r.client.Dataset("analytics").Table("event_stream")
	_ = table.Inserter()
	return nil
}
"#,
    );

    let store = ws.scan();
    let queries = query_strings(&store, "MATCH (q:Query) RETURN q.name");
    assert!(
        queries.iter().any(|q| q.to_ascii_uppercase().contains("SELECT")),
        "expected SELECT Query for BigQuery, got {queries:?}"
    );

    let uses_db = query_strings(&store, "MATCH ()-[:USES_DB]->(d:Database) RETURN lower(d.name)");
    assert!(
        uses_db.iter().any(|d| d.contains("bigquery")),
        "expected bigquery USES_DB; got {uses_db:?}"
    );

    let tables = query_strings(&store, "MATCH (t:Table) RETURN lower(t.name)");
    assert!(
        tables.iter().any(|t| t == "historical_events"),
        "expected historical_events table; got {tables:?}"
    );

    let datasets_or_tables = query_strings(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Table', 'DataSet'] RETURN lower(n.name)",
    );
    assert!(
        datasets_or_tables.iter().any(|n| n == "event_stream"),
        "expected event_stream dataset/table; got {datasets_or_tables:?}"
    );
}

#[test]
fn pubsub_worker_def_and_constants_extracts_normalized_topics() {
    let ws = TempWorkspace::new("pubsub");
    ws.write(
        "ingest.go",
        r#"package ingest

import (
	"context"
	"cloud.google.com/go/pubsub"
)

const (
	TopicImpression = "IMPRESSION_TOPIC"
	TopicConversion = "CONVERSION_TOPIC"
)

type ConversionV1 struct {
	ImpressionID string `json:"impression_id" event_type:"TYPE_CPV1"`
}

type WorkerDef struct {
	TopicID string
	SubID   string
}

func StartIngest(ctx context.Context) {
	_ = []WorkerDef{
		{
			TopicID: "ImpressionTopic",
			SubID:   "aggregator-impressions-sub",
		},
		{
			TopicID: "ConversionTopic",
			SubID:   "aggregator-conversions-sub",
		},
	}
}
"#,
    );

    let store = ws.scan();
    let subs = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name",
    );
    for exp in ["IMPRESSION_TOPIC", "CONVERSION_TOPIC", "TYPE_CPV1"] {
        assert!(
            subs.iter().any(|t| t == exp),
            "expected SUBSCRIBES_TO Topic '{exp}'; got {subs:?}"
        );
    }
}

#[test]
fn dapr_pubsub_publish_and_subscribe_extracts_topics() {
    let ws = TempWorkspace::new("dapr_pubsub");
    ws.write(
        "pubsub.go",
        r#"package main

import (
	"context"
	dapr "github.com/dapr/go-sdk/client"
)

type Subscription struct {
	PubsubName string `json:"pubsubname"`
	Topic      string `json:"topic"`
	Route      string `json:"route"`
}

func Run(ctx context.Context, client dapr.Client) error {
	_ = Subscription{
		PubsubName: "order-pubsub",
		Topic:      "orders-received",
		Route:      "/orders",
	}

	err := client.PublishEvent(ctx, "order-pubsub", "orders-processed", []byte("data"))
	return err
}
"#,
    );

    let store = ws.scan();
    let subs = query_strings(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name",
    );
    let pubs = query_strings(
        &store,
        "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        subs.iter().any(|t| t.contains("orders-received")),
        "expected SUBSCRIBES_TO orders-received; got {subs:?}"
    );
    assert!(
        pubs.iter().any(|t| t.contains("orders-processed")),
        "expected PUBLISHES_TO orders-processed; got {pubs:?}"
    );
}

#[test]
fn firestore_collections_extracts_table_and_database_references() {
    let ws = TempWorkspace::new("firestore");
    ws.write(
        "main.go",
        r#"package main

import (
	"context"
	"cloud.google.com/go/firestore"
)

func getTrainerHours(ctx context.Context, client *firestore.Client) {
	_ = client.Collection("trainer-hours")
	_ = client.Collection("trainings")
}
"#,
    );

    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH ()-[:USES_DB]->(d:Database) RETURN lower(d.name)");
    assert!(
        dbs.iter().any(|d| d == "firestore"),
        "expected USES_DB firestore; got {dbs:?}"
    );
    let ds = query_strings(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Table', 'DataSet'] RETURN lower(n.name)",
    );
    assert!(
        ds.iter().any(|n| n == "trainer-hours"),
        "expected trainer-hours dataset/table; got {ds:?}"
    );
    assert!(
        ds.iter().any(|n| n == "trainings"),
        "expected trainings dataset/table; got {ds:?}"
    );
}

#[test]
fn grpc_server_and_client_calls_extracts_endpoints_and_call_edges() {
    let ws = TempWorkspace::new("grpc_srv_cli");
    ws.write(
        "main.go",
        r#"package main

import (
	"context"
	"google.golang.org/grpc"
)

type TrainerServiceClient interface {
	ScheduleTraining(ctx context.Context, in *UpdateHourRequest) (*Empty, error)
}

type UpdateHourRequest struct {}
type Empty struct {}

type TrainerGrpc struct {
	client TrainerServiceClient
}

func (s TrainerGrpc) Schedule(ctx context.Context) error {
	_, err := s.client.ScheduleTraining(ctx, &UpdateHourRequest{})
	return err
}

type GrpcServer struct {}

func (g GrpcServer) ScheduleTraining(ctx context.Context, req *UpdateHourRequest) (*Empty, error) {
	return &Empty{}, nil
}
"#,
    );

    let store = ws.scan();
    let eps = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    assert!(
        eps.iter().any(|e| e.contains("ScheduleTraining")),
        "expected Endpoint containing ScheduleTraining; got {eps:?}"
    );

    let ext = query_pairs(
        &store,
        "MATCH (es:ExternalService) RETURN lower(es.name), coalesce(es.target, '')",
    );
    assert!(
        ext.iter()
            .any(|(n, t)| n.contains("trainer") && t.contains("ScheduleTraining")),
        "expected ExternalService containing trainer & ScheduleTraining; got {ext:?}"
    );
}

// =============================================================================
// 3. GoPolicyGraphRegressionTests.cs (2 tests)
// =============================================================================

#[test]
fn go_standard_layout_with_cmd_main_servemux_pgx_and_sqlite_resolves_contracts_lineage_and_dead_code() {
    let ws = TempWorkspace::new("policy_graph");
    ws.write(
        "server/go.mod",
        r#"module policygraph

go 1.22

require (
    github.com/jackc/pgx/v5 v5.6.0
    modernc.org/sqlite v1.30.1
)
"#,
    );
    ws.write(
        "server/internal/config/config.go",
        r#"package config

type Config struct {
    PostgresDSN string
    SqlitePath  string
}

func Load() Config {
    return Config{PostgresDSN: "postgres://localhost/pg", SqlitePath: "qa.db"}
}
"#,
    );
    ws.write(
        "server/internal/auth/auth.go",
        r#"package auth

import (
    "errors"
    "net/http"
)

type SessionStore interface {
    RevokeSession(jti string) error
}

type Identity struct {
    Email string
}

type Manager struct {
    secret   string
    sessions SessionStore
}

func NewManager(secret string, sessions SessionStore) *Manager {
    return &Manager{secret: secret, sessions: sessions}
}

func (m *Manager) CurrentUser(r *http.Request) (*Identity, error) {
    if m.secret == "" {
        return nil, errors.New("missing secret")
    }
    return &Identity{Email: "user@example.com"}, nil
}

func (m *Manager) RevokeToken(jti string) error {
    if jti == "" {
        return errors.New("empty jti")
    }
    return m.sessions.RevokeSession(jti)
}
"#,
    );
    ws.write(
        "server/internal/auth/oidc.go",
        r#"package auth

import (
    "errors"
    "net/http"
    "net/url"
)

type OIDCProvider struct {
    httpClient *http.Client
}

func NewOIDCProvider() *OIDCProvider {
    return &OIDCProvider{httpClient: &http.Client{}}
}

func (p *OIDCProvider) CompleteAuth(u *url.URL) error {
    code := u.Query().Get("code")
    if code == "" {
        return errors.New("missing code")
    }
    return nil
}
"#,
    );
    ws.write(
        "server/internal/auth/oidc_test.go",
        r#"package auth

import (
    "database/sql"
    "testing"
)

func TestOIDCSmoke(t *testing.T) {
    var db *sql.DB
    if db != nil {
        _, _ = db.Query("SELECT 1 FROM test_only_table")
    }
}
"#,
    );
    ws.write(
        "server/internal/eastereggs/eggs.go",
        r#"package eastereggs

import "policygraph/internal/store"

type EggMeta struct {
    Key   string
    Title string
}

type Manager struct {
    store *store.Store
}

func NewManager(st *store.Store) *Manager {
    return &Manager{store: st}
}

func All() []EggMeta {
    return []EggMeta{{Key: "kermit", Title: "Kermit"}}
}
"#,
    );
    ws.write(
        "server/internal/gemini/client.go",
        r#"package gemini

import "errors"

type Client struct {
    model string
}

func NewClient(model string) *Client {
    return &Client{model: model}
}

func (c *Client) Summarize(prompt string) (string, error) {
    if c.model == "" {
        return "", errors.New("missing model")
    }
    return prompt, nil
}
"#,
    );
    ws.write(
        "server/internal/cypher/pg.go",
        r#"package cypher

import (
    "context"
    "github.com/jackc/pgx/v5/pgxpool"
)

type Client struct {
    pool *pgxpool.Pool
}

type Retriever struct {
    client *Client
    pool   *pgxpool.Pool
}

func NewRetriever(pool *pgxpool.Pool) *Retriever {
    return &Retriever{client: &Client{pool: pool}, pool: pool}
}

func (r *Retriever) QueryNodes(ctx context.Context) error {
    _, err := r.pool.Query(ctx, "SELECT id, label FROM nodes WHERE active = true")
    return err
}
"#,
    );
    ws.write(
        "server/internal/store/store.go",
        r#"package store

import (
    "database/sql"
    _ "modernc.org/sqlite"
)

type Store struct {
    db *sql.DB
}

func New(path string) (*Store, error) {
    db, err := sql.Open("sqlite", path)
    if err != nil {
        return nil, err
    }
    st := &Store{db: db}
    if err := st.initSQLite(); err != nil {
        return nil, err
    }
    return st, nil
}

func (s *Store) initSQLite() error {
    _, err := s.db.Exec("CREATE TABLE IF NOT EXISTS qa_entries (id TEXT PRIMARY KEY, question TEXT)")
    if err != nil {
        return err
    }
    _, err = s.db.Exec("CREATE TABLE IF NOT EXISTS easter_egg_settings (key TEXT PRIMARY KEY, enabled INTEGER)")
    return err
}

func (s *Store) SaveHistory(question string) error {
    _, err := s.db.Exec("INSERT INTO qa_entries (id, question) VALUES ('1', ?)", question)
    return err
}

func (s *Store) ListHistory(limit string) error {
    _, err := s.db.Query("SELECT id, question FROM qa_entries LIMIT 10")
    return err
}

func UnusedLegacyTopLevel() {}
"#,
    );
    ws.write(
        "server/internal/store/users.go",
        r#"package store

import "errors"

func (s *Store) RevokeSession(jti string) error {
    if jti == "" {
        return errors.New("invalid session")
    }
    _, err := s.db.Exec("INSERT INTO user_sessions (jti, revoked_at) VALUES (?, 'now')", )
    return err
}
"#,
    );
    ws.write(
        "server/internal/httpapi/handlers_auth.go",
        r#"package httpapi

import (
    "net/http"
    "policygraph/internal/auth"
    "policygraph/internal/store"
)

type authHandlers struct {
    auth  *auth.Manager
    oidc  *auth.OIDCProvider
    store *store.Store
}

func (h *authHandlers) handleLogout(w http.ResponseWriter, r *http.Request) {
    _ = h.auth.RevokeToken("jti-1")
    http.SetCookie(w, &http.Cookie{Name: "session", Value: "", MaxAge: -1})
}
"#,
    );
    ws.write(
        "server/internal/httpapi/server.go",
        r#"package httpapi

import (
    "net/http"
    "policygraph/internal/auth"
    "policygraph/internal/cypher"
    "policygraph/internal/eastereggs"
    "policygraph/internal/gemini"
    "policygraph/internal/store"
)

type Server struct {
    auth      *authHandlers
    authMgr   *auth.Manager
    store     *store.Store
    retriever *cypher.Retriever
    llm       *gemini.Client
}

func NewServer(authMgr *auth.Manager, oidc *auth.OIDCProvider, st *store.Store, ret *cypher.Retriever, llm *gemini.Client) *http.ServeMux {
    s := &Server{
        auth:      &authHandlers{auth: authMgr, oidc: oidc, store: st},
        authMgr:   authMgr,
        store:     st,
        retriever: ret,
        llm:       llm,
    }
    mux := http.NewServeMux()
    mux.HandleFunc("POST /api/auth/logout", s.auth.handleLogout)
    mux.HandleFunc("POST /api/ask/stream", s.withAuth(s.handleAsk))
    mux.HandleFunc("GET /api/history", s.handleHistory)
    mux.HandleFunc("GET /api/eggs", s.handleEggs)
    return mux
}

func (s *Server) withAuth(next http.HandlerFunc) http.HandlerFunc {
    return func(w http.ResponseWriter, r *http.Request) {
        _, _ = s.authMgr.CurrentUser(r)
        next(w, r)
    }
}

func (s *Server) handleAsk(w http.ResponseWriter, r *http.Request) {
    _ = s.retriever.QueryNodes(r.Context())
    _, _ = s.llm.Summarize("q")
    _ = s.store.SaveHistory("q")
}

func (s *Server) handleHistory(w http.ResponseWriter, r *http.Request) {
    limit := r.URL.Query().Get("limit")
    _ = s.store.ListHistory(limit)
}

func (s *Server) handleEggs(w http.ResponseWriter, r *http.Request) {
    _ = eastereggs.All()
}
"#,
    );
    ws.write(
        "server/cmd/policy-qa/main.go",
        r#"package main

import (
    "context"
    "net/http"
    "github.com/jackc/pgx/v5/pgxpool"
    "policygraph/internal/auth"
    "policygraph/internal/config"
    "policygraph/internal/cypher"
    "policygraph/internal/eastereggs"
    "policygraph/internal/gemini"
    "policygraph/internal/httpapi"
    "policygraph/internal/store"
)

func main() {
    cfg := config.Load()
    pool, _ := pgxpool.New(context.Background(), cfg.PostgresDSN)
    st, _ := store.New(cfg.SqlitePath)
    _ = eastereggs.NewManager(st)
    mgr := auth.NewManager("secret", st)
    oidc := auth.NewOIDCProvider()
    ret := cypher.NewRetriever(pool)
    llm := gemini.NewClient("gemini-2.5-flash")
    mux := httpapi.NewServer(mgr, oidc, st, ret, llm)
    _ = http.ListenAndServe(":8080", mux)
}
"#,
    );

    let store = ws.scan();

    // Bug #1A: Single-binary Go module (`server/go.mod` `module policygraph`) stays 1 unified Project (`policygraph`)
    let project_names = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert!(
        project_names.len() == 1 && project_names[0] == "policygraph",
        "expected single Project 'policygraph', got {project_names:?}"
    );

    // Bug #1B: Live cross-package exported symbols are NOT falsely flagged as dead_code, while UnusedLegacyTopLevel IS flagged
    let dead_res = check_structural_anomalies(&store, "dead_code", Some("policygraph"), 100);
    assert!(!dead_res.is_error, "dead_code query failed");
    let ce_server::ContentBlock::Text { text: dead_text } = &dead_res.content[0];
    assert!(
        dead_text.contains("UnusedLegacyTopLevel"),
        "expected UnusedLegacyTopLevel in dead_code:\n{dead_text}"
    );
    for live in [
        "NewManager",
        "NewRetriever",
        "NewClient",
        "NewServer",
        "handleLogout",
        "handleAsk",
        "handleEggs",
        "UnusedNoMatchSentinel",
    ] {
        if live == "UnusedNoMatchSentinel" {
            continue;
        }
        assert!(
            !dead_text.contains(&format!("| {live} |")) && !dead_text.contains(&format!("`{live}`")),
            "live symbol '{live}' must not be flagged as dead_code:\n{dead_text}"
        );
    }

    // Bug #2: get_service_contracts("policygraph") returns all ingress endpoints and BOTH SQLite & PostgreSQL
    let contracts_res = get_service_contracts(&store, "policygraph", "all", None, 4);
    assert!(!contracts_res.is_error, "get_service_contracts failed");
    let ce_server::ContentBlock::Text { text: contracts_text } = &contracts_res.content[0];
    for ep in ["POST:/api/auth/logout", "POST:/api/ask/stream", "GET:/api/eggs"] {
        assert!(
            contracts_text.contains(ep),
            "expected '{ep}' in service contracts:\n{contracts_text}"
        );
    }
    let contracts_low = contracts_text.to_ascii_lowercase();
    assert!(
        contracts_low.contains("sqlite") && contracts_low.contains("postgres"),
        "expected both SQLite and PostgreSQL in service contracts:\n{contracts_text}"
    );

    // Bug #3: C3 view checks (single Store, no URL.Query SQL, no *_test.go queries, proper Type disambiguation)
    let store_nodes = query_strings(
        &store,
        "MATCH (t:Type {name: 'Store'}) RETURN t.id",
    );
    assert_eq!(
        store_nodes.len(),
        1,
        "sibling receiver methods in users.go must not synthesize duplicate Type:Store; got {store_nodes:?}"
    );

    let ctx = ServerContext {
        workspace_root: ws.root.clone(),
        db_path: Some(ws.db.clone()),
        version: "2.0.0".to_owned(),
        parsers: Arc::new(ParserRegistry::new()),
    };
    let c3 = build_view_graph_dto(&ctx, "c3-components", Some("server"), false).expect("c3 view");
    let c3_nodes = c3["nodes"].as_array().expect("c3 nodes");
    let c3_edges = c3["edges"].as_array().expect("c3 edges");

    for qn in c3_nodes
        .iter()
        .filter(|n| n["kind"].as_str() == Some("Query"))
    {
        let name = qn["name"].as_str().unwrap_or("");
        let fp = qn["filePath"].as_str().or_else(|| qn["file_path"].as_str()).unwrap_or("");
        assert!(
            name != "PostgreSQL: Query" && name != "SQL: Query" && !fp.ends_with("_test.go"),
            "zero-arg URL.Query() and *_test.go queries must not appear in C3: {qn}"
        );
    }

    let find_c3_id = |kind: &str, name: &str, path_sub: Option<&str>| -> Option<String> {
        c3_nodes.iter().find_map(|n| {
            if n["kind"].as_str() == Some(kind) && n["name"].as_str() == Some(name) {
                if let Some(sub) = path_sub {
                    let fp = n["filePath"].as_str().or_else(|| n["file_path"].as_str()).unwrap_or("");
                    if !fp.contains(sub) {
                        return None;
                    }
                }
                n["id"].as_str().map(str::to_owned)
            } else {
                None
            }
        })
    };

    let oidc_id = find_c3_id("Type", "OIDCProvider", None).expect("OIDCProvider in C3");
    let cypher_client_id = find_c3_id("Type", "Client", Some("cypher")).expect("cypher.Client in C3");
    assert!(
        !c3_edges
            .iter()
            .any(|e| e["source"].as_str() == Some(&oidc_id) && e["target"].as_str() == Some(&cypher_client_id)),
        "*http.Client in OIDCProvider must not resolve to internal cypher.Client"
    );

    // Bug #4: Raw SQL data lineage diagram renders non-empty accessors and tables
    let svc = AnalysisService::new(&store);
    let lineage_mermaid = svc
        .export_diagram(DiagramFormat::Mermaid, DiagramType::DataLineage, None, false)
        .expect("export lineage mermaid");
    for needle in ["qa_entries", "nodes", "SaveHistory", "QueryNodes", "WRITES_TO", "READS_FROM"] {
        assert!(
            lineage_mermaid.contains(needle),
            "expected '{needle}' in lineage mermaid:\n{lineage_mermaid}"
        );
    }

    drop(ctx);
    drop(store);

    // Bug #5: Incremental no-op scan skips rescan when files are unchanged
    let second_report = ws.scan_report(false);
    assert!(
        second_report.was_noop_fast_path && second_report.files_parsed == 0,
        "unchanged workspace incremental scan should skip reindex, got {:?}",
        second_report
    );
}

#[test]
fn go_multi_binary_layout_with_multiple_cmd_targets_preserves_subprojects_and_links_shared_internal_calls() {
    let ws = TempWorkspace::new("go_multibin");
    ws.write("go.mod", "module example.com/monogo\n\ngo 1.22\n");
    ws.write(
        "internal/shared/shared.go",
        r#"package shared

type Dispatcher struct{}

func NewDispatcher() *Dispatcher {
    return &Dispatcher{}
}
"#,
    );
    ws.write(
        "cmd/api-server/main.go",
        r#"package main

import "example.com/monogo/internal/shared"

func main() {
    _ = shared.NewDispatcher()
}
"#,
    );
    ws.write(
        "cmd/bg-worker/main.go",
        r#"package main

import "example.com/monogo/internal/shared"

func main() {
    _ = shared.NewDispatcher()
}
"#,
    );

    let store = ws.scan();
    let project_names: BTreeSet<String> =
        query_strings(&store, "MATCH (p:Project) RETURN p.name")
            .into_iter()
            .collect();
    assert!(
        project_names.contains("api-server"),
        "expected api-server project in {project_names:?}"
    );
    assert!(
        project_names.contains("bg-worker"),
        "expected bg-worker project in {project_names:?}"
    );

    let dead_res = check_structural_anomalies(&store, "dead_code", None, 100);
    assert!(!dead_res.is_error);
    let ce_server::ContentBlock::Text { text: dead_text } = &dead_res.content[0];
    assert!(
        !dead_text.contains("NewDispatcher") && !dead_text.contains("| Dispatcher |"),
        "shared Dispatcher / NewDispatcher used by cmd binaries must not be dead_code:\n{dead_text}"
    );
}
