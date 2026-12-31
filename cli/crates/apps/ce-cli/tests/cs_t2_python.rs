//! Tier-2 Python (and Python/Terraform grammar regression) test suites ported from
//! `code-explorer-cs/cli/tests`:
//! - `FastApiParserTests.cs` (9 tests)
//! - `PythonHttpClientTests.cs` (3 tests)
//! - `PythonWebFrameworksTests.cs` (2 tests)
//! - `PolyglotPythonCallersAndDepsRegressionTests.cs` (3 tests)
//! - `PythonAndTerraformGrammarRegressionTests.cs` (4 tests)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::{AnalysisService, DependencyScope};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_infra::terraform::TerraformParser;
use ce_parser_js::JsPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_python::files::python::PythonParser;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry};
use ce_storage::GraphStore;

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
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&PythonPlatform);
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
            "ce2_t2_py_{tag}_{}_{}",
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

// ============================================================================
// FastApiParserTests.cs (9 tests)
// ============================================================================

#[test]
fn fastapi_basic_route_methods_parsed_as_endpoints() {
    let ws = TempWorkspace::new("fastapi_basic");
    ws.write("requirements.txt", "fastapi>=0.110.0\n");
    ws.write(
        "main.py",
        r#"from fastapi import FastAPI

app = FastAPI()

@app.get("/")
def read_root():
    return {"message": "Hello World"}

@app.post("/items")
async def create_item():
    return {"item": "created"}

@app.put("/items/{item_id}")
def update_item(item_id: int):
    return {"item_id": item_id}

@app.delete("/items/{item_id}")
def delete_item(item_id: int):
    return {"deleted": True}
"#,
    );

    let store = ws.scan();
    let eps = query_triples(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, ''), coalesce(e.protocol, '')",
    );
    assert_eq!(eps.len(), 4, "expected 4 FastAPI endpoints, got: {eps:?}");
    assert!(eps.iter().any(|(m, r, p)| m == "GET" && r == "/" && p == "REST"), "eps={eps:?}");
    assert!(eps.iter().any(|(m, r, _)| m == "POST" && r == "/items"), "eps={eps:?}");
    assert!(eps.iter().any(|(m, r, _)| m == "PUT" && r == "/items/{item_id}"), "eps={eps:?}");
    assert!(eps.iter().any(|(m, r, _)| m == "DELETE" && r == "/items/{item_id}"), "eps={eps:?}");
}

#[test]
fn fastapi_api_router_resolves_prefix() {
    let ws = TempWorkspace::new("fastapi_router_prefix");
    ws.write("requirements.txt", "fastapi>=0.110.0\n");
    ws.write(
        "users.py",
        r#"from fastapi import APIRouter

router = APIRouter(prefix="/api/v1/users", tags=["users"])

@router.get("/")
def list_users():
    return []

@router.post("/{user_id}/activate")
def activate_user(user_id: int):
    return {"status": "active"}
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, '')",
    );
    assert_eq!(eps.len(), 2, "expected 2 APIRouter endpoints, got: {eps:?}");
    assert!(eps.iter().any(|(m, r)| m == "GET" && r == "/api/v1/users"), "eps={eps:?}");
    assert!(
        eps.iter().any(|(m, r)| m == "POST" && r == "/api/v1/users/{user_id}/activate"),
        "eps={eps:?}"
    );
}

#[test]
fn fastapi_app_include_router_resolves_prefix() {
    let ws = TempWorkspace::new("fastapi_include_router");
    ws.write("requirements.txt", "fastapi>=0.110.0\n");
    ws.write(
        "main.py",
        r#"from fastapi import FastAPI, APIRouter

app = FastAPI()
order_router = APIRouter()

app.include_router(order_router, prefix="/orders")

@order_router.get("/{order_id}")
def get_order(order_id: str):
    return {"order": order_id}
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, '')",
    );
    assert_eq!(eps.len(), 1, "expected 1 include_router endpoint, got: {eps:?}");
    assert_eq!(eps[0], ("GET".to_string(), "/orders/{order_id}".to_string()));
}

#[test]
fn fastapi_include_router_cross_module_import_alias_resolves_mount_prefix() {
    let ws = TempWorkspace::new("fastapi_xmod_alias");
    ws.write("requirements.txt", "fastapi>=0.110.0\n");
    ws.write("app/__init__.py", "");
    ws.write("app/routers/__init__.py", "");
    ws.write(
        "app/main.py",
        r#"from fastapi import FastAPI

from app.routers.ofp import router as ofp_router

app = FastAPI()

def setup_routes():
    app.include_router(ofp_router, prefix="/api/v1")
"#,
    );
    ws.write(
        "app/routers/ofp.py",
        r#"from fastapi import APIRouter

router = APIRouter(prefix="/ofp")

@router.get("/items")
def list_items():
    return []
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, '')",
    );
    assert!(
        eps.iter().any(|(m, r)| m == "GET" && r == "/api/v1/ofp/items"),
        "expected GET /api/v1/ofp/items via cross-module include_router alias, got: {eps:?}"
    );
}

#[test]
fn fastapi_include_router_relative_import_resolves_mount_prefix() {
    let ws = TempWorkspace::new("fastapi_rel_import");
    ws.write("requirements.txt", "fastapi>=0.110.0\n");
    ws.write("routers/__init__.py", "");
    ws.write(
        "main.py",
        r#"from fastapi import FastAPI

from .routers import ofp

app = FastAPI()

def setup_routes():
    app.include_router(ofp.router, prefix="/api/v1")
"#,
    );
    ws.write(
        "routers/ofp.py",
        r#"from fastapi import APIRouter

router = APIRouter()

@router.get("/items")
def list_items():
    return []
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, '')",
    );
    assert!(
        eps.iter().any(|(m, r)| m == "GET" && r == "/api/v1/items"),
        "expected GET /api/v1/items via relative include_router, got: {eps:?}"
    );
}

#[test]
fn fastapi_websocket_and_api_route_parsed_correctly() {
    let ws = TempWorkspace::new("fastapi_ws_apiroute");
    ws.write("requirements.txt", "fastapi>=0.110.0\n");
    ws.write(
        "main.py",
        r#"from fastapi import FastAPI, WebSocket

app = FastAPI()

@app.websocket("/ws/notifications")
async def websocket_notifications(ws: WebSocket):
    await ws.accept()

@app.api_route("/sync", methods=["GET", "POST"])
def sync_data():
    return {"synced": True}
"#,
    );

    let store = ws.scan();
    let eps = query_triples(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, ''), coalesce(e.protocol, '')",
    );
    assert!(
        eps.iter().any(|(_, r, p)| r == "/ws/notifications" && (p == "WS" || p == "WEBSOCKET")),
        "expected WS endpoint /ws/notifications, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|(m, r, _)| r == "/sync" && m == "GET,POST")
            || (eps.iter().any(|(m, r, _)| r == "/sync" && m == "GET")
                && eps.iter().any(|(m, r, _)| r == "/sync" && m == "POST")),
        "expected api_route /sync with GET and POST, got: {eps:?}"
    );
}

#[test]
fn fastapi_payload_schemas_extracted_from_models_and_annotations() {
    let ws = TempWorkspace::new("fastapi_payloads");
    ws.write("requirements.txt", "fastapi>=0.110.0\npydantic>=2.0.0\n");
    ws.write(
        "main.py",
        r#"from fastapi import FastAPI, Body
from typing import List
from pydantic import BaseModel

class UserCreate(BaseModel):
    username: str

class UserResponse(BaseModel):
    id: int
    username: str

class OrderDto(BaseModel):
    order_id: str

app = FastAPI()

@app.post("/users", response_model=UserResponse, status_code=201, summary="Create a user")
def create_user(payload: UserCreate):
    return {"id": 1, "username": payload.username}

@app.get("/orders", response_model=List[OrderDto])
def list_orders():
    return []

@app.put("/custom")
def custom_action(data: dict = Body(...)) -> UserResponse:
    return None
"#,
    );

    let store = ws.scan();
    let empty = BTreeMap::new();
    let res = store
        .execute_cypher(
            "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, ''), coalesce(e.request_type, ''), coalesce(e.response_type, coalesce(e.response_model, '')), coalesce(e.status_code, ''), coalesce(e.summary, '')",
            &empty,
        )
        .expect("query Endpoint payloads");
    let rows: Vec<Vec<String>> = res
        .rows
        .iter()
        .map(|r| r.iter().map(str_cell).collect())
        .collect();
    assert_eq!(rows.len(), 3, "expected 3 endpoints, got: {rows:?}");

    let create_ep = rows
        .iter()
        .find(|r| r[0] == "POST" && r[1] == "/users")
        .unwrap_or_else(|| panic!("missing POST /users in {rows:?}"));
    assert_eq!(create_ep[2], "UserCreate", "request_type mismatch: {create_ep:?}");
    assert_eq!(create_ep[3], "UserResponse", "response_type mismatch: {create_ep:?}");
    assert_eq!(create_ep[4], "201", "status_code mismatch: {create_ep:?}");
    assert_eq!(create_ep[5], "Create a user", "summary mismatch: {create_ep:?}");

    let list_ep = rows
        .iter()
        .find(|r| r[0] == "GET" && r[1] == "/orders")
        .unwrap_or_else(|| panic!("missing GET /orders in {rows:?}"));
    assert_eq!(list_ep[3], "OrderDto", "response_type mismatch: {list_ep:?}");

    let custom_ep = rows
        .iter()
        .find(|r| r[0] == "PUT" && r[1] == "/custom")
        .unwrap_or_else(|| panic!("missing PUT /custom in {rows:?}"));
    assert_eq!(custom_ep[2], "dict", "request_type mismatch: {custom_ep:?}");
    assert_eq!(custom_ep[3], "UserResponse", "response_type mismatch: {custom_ep:?}");
}

#[test]
fn fastapi_dependencies_and_security_scopes_extracted() {
    let ws = TempWorkspace::new("fastapi_depends");
    ws.write("requirements.txt", "fastapi>=0.110.0\n");
    ws.write(
        "main.py",
        r#"from fastapi import FastAPI, Depends, Security

def get_db():
    return None

def get_current_user():
    return "user"

app = FastAPI()

@app.get("/admin/dashboard")
def admin_view(
    db = Depends(get_db),
    user = Security(get_current_user, scopes=["admin", "metrics:read"])
):
    return {"admin": True}
"#,
    );

    let store = ws.scan();
    let roles = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.route, ''), coalesce(e.required_roles, '')",
    );
    assert!(
        roles.iter().any(|(r, rr)| r == "/admin/dashboard" && rr == "admin,metrics:read"),
        "expected required_roles='admin,metrics:read', got: {roles:?}"
    );

    let calls = query_pairs(
        &store,
        "MATCH (e:Endpoint)-[:CALLS]->(fn:Function) RETURN e.route, fn.name",
    );
    assert!(
        calls.iter().any(|(_, f)| f == "get_db"),
        "expected Endpoint CALLS get_db, got: {calls:?}"
    );
    assert!(
        calls.iter().any(|(_, f)| f == "get_current_user"),
        "expected Endpoint CALLS get_current_user, got: {calls:?}"
    );

    let triggers = query_pairs(
        &store,
        "MATCH (e:Endpoint)-[:TRIGGERS]->(fn:Function) RETURN e.route, fn.name",
    );
    assert!(
        triggers.iter().any(|(_, f)| f == "admin_view"),
        "expected Endpoint TRIGGERS admin_view, got: {triggers:?}"
    );
}

#[test]
fn fastapi_component_parser_classifies_project_manifest() {
    let ws = TempWorkspace::new("fastapi_manifest");
    ws.write(
        "service/requirements.txt",
        "fastapi>=0.110.0\nuvicorn>=0.29.0\npydantic>=2.0.0\n",
    );
    ws.write(
        "service/main.py",
        r#"from fastapi import FastAPI
app = FastAPI()
@app.get("/health")
def health():
    return {"ok": True}
"#,
    );

    let store = ws.scan();
    let projs = query_triples(
        &store,
        "MATCH (p) WHERE p.name = 'service' RETURN labels(p)[0], coalesce(p.project_type, ''), coalesce(p.ecosystem, '')",
    );
    assert!(
        projs.iter().any(|(lbl, _, eco)| lbl == "Service" && eco == "python"),
        "expected FastAPI project classified as Service (python), got: {projs:?}"
    );
}

// ============================================================================
// PythonHttpClientTests.cs (3 tests)
// ============================================================================

#[test]
fn requests_calls_and_sessions_extracts_external_services() {
    let ws = TempWorkspace::new("py_requests");
    ws.write("requirements.txt", "requests>=2.31.0\n");
    ws.write(
        "client.py",
        r#"import requests

def fetch_data():
    r1 = requests.get('https://api.github.com/users')
    r2 = requests.post(url='https://httpbin.org/post', json={'key': 'val'})

    with requests.Session() as session:
        r3 = session.get('https://api.acme-svc.io/items')

    # Dict get should NOT be classified as external service
    headers = {'Authorization': 'Bearer xxx'}
    token = headers.get('Authorization')
"#,
    );

    let store = ws.scan();
    let exts = query_pairs(
        &store,
        "MATCH (e:ExternalService) RETURN lower(e.name), coalesce(e.target, '')",
    );
    assert_eq!(exts.len(), 3, "expected exactly 3 ExternalService nodes (not headers.get), got: {exts:?}");
    assert!(exts.iter().any(|(n, t)| n.contains("api.github.com") && t.contains("/users")), "exts={exts:?}");
    assert!(exts.iter().any(|(n, t)| n.contains("httpbin.org") && t.contains("/post")), "exts={exts:?}");
    assert!(exts.iter().any(|(n, t)| n.contains("api.acme-svc.io") && t.contains("/items")), "exts={exts:?}");
}

#[test]
fn httpx_calls_and_clients_extracts_external_services() {
    let ws = TempWorkspace::new("py_httpx");
    ws.write("requirements.txt", "httpx>=0.27.0\n");
    ws.write(
        "httpx_client.py",
        r#"import httpx

def sync_httpx():
    r1 = httpx.get('https://api.stripe.com/v1/charges')

    with httpx.Client() as client:
        r2 = client.get('https://api.stripe.com/v1/customers')

async def async_httpx():
    async with httpx.AsyncClient() as client:
        r3 = await client.post('https://api.stripe.com/v1/refunds', json={'amount': 100})
"#,
    );

    let store = ws.scan();
    let exts = query_pairs(
        &store,
        "MATCH (fn:Function)-[:SERVICE_CALL]->(e:ExternalService) RETURN fn.name, lower(e.name)",
    );
    assert!(
        exts.iter().any(|(fn_n, e_n)| fn_n == "sync_httpx" && e_n.contains("api.stripe.com")),
        "expected sync_httpx SERVICE_CALL api.stripe.com, got: {exts:?}"
    );
    assert!(
        exts.iter().any(|(fn_n, e_n)| fn_n == "async_httpx" && e_n.contains("api.stripe.com")),
        "expected async_httpx SERVICE_CALL api.stripe.com, got: {exts:?}"
    );
    let lits = query_strings(&store, "MATCH (l:CallLiteral) RETURN l.value");
    assert!(lits.iter().any(|v| v.contains("/v1/charges")), "expected /v1/charges, got: {lits:?}");
    assert!(lits.iter().any(|v| v.contains("/v1/customers")), "expected /v1/customers, got: {lits:?}");
    assert!(lits.iter().any(|v| v.contains("/v1/refunds")), "expected /v1/refunds, got: {lits:?}");
}

#[test]
fn aiohttp_client_session_extracts_external_services() {
    let ws = TempWorkspace::new("py_aiohttp");
    ws.write("requirements.txt", "aiohttp>=3.9.0\n");
    ws.write(
        "aio_client.py",
        r#"import aiohttp

async def run_aio():
    async with aiohttp.ClientSession() as session:
        async with session.get('https://api.weather.gov/alerts') as resp:
            data = await resp.json()

    resp2 = await aiohttp.ClientSession().post('https://api.weather.gov/stations')
"#,
    );

    let store = ws.scan();
    let exts = query_pairs(
        &store,
        "MATCH (fn:Function)-[:SERVICE_CALL]->(e:ExternalService) RETURN fn.name, lower(e.name)",
    );
    assert!(
        exts.iter().any(|(fn_n, e_n)| fn_n == "run_aio" && e_n.contains("api.weather.gov")),
        "expected run_aio SERVICE_CALL api.weather.gov, got: {exts:?}"
    );
    let lits = query_strings(&store, "MATCH (l:CallLiteral) RETURN l.value");
    assert!(lits.iter().any(|v| v.contains("/alerts")), "expected /alerts, got: {lits:?}");
    assert!(lits.iter().any(|v| v.contains("/stations")), "expected /stations, got: {lits:?}");
}

// ============================================================================
// PythonWebFrameworksTests.cs (2 tests)
// ============================================================================

#[test]
fn flask_routes_and_blueprints_extracts_endpoints_and_handlers() {
    let ws = TempWorkspace::new("py_flask");
    ws.write("requirements.txt", "flask>=3.0.0\n");
    ws.write(
        "app.py",
        r#"from flask import Flask, Blueprint

app = Flask(__name__)
bp = Blueprint('api_v1', __name__, url_prefix='/api/v1')

@app.route('/health')
def health_check():
    return {'status': 'healthy'}

@bp.route('/items', methods=['POST'])
def create_item():
    return {'id': 1}

@app.get('/users/<int:user_id>')
def get_user(user_id):
    return {'id': user_id}
"#,
    );

    let store = ws.scan();
    let eps = query_triples(
        &store,
        "MATCH (e:Endpoint)-[:TRIGGERS]->(fn:Function) RETURN coalesce(e.http_method, ''), coalesce(e.route, ''), fn.name",
    );
    assert!(
        eps.iter().any(|(m, r, f)| m == "GET" && r == "/health" && f == "health_check"),
        "expected GET /health -> health_check, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|(m, r, f)| m == "POST" && r == "/api/v1/items" && f == "create_item"),
        "expected POST /api/v1/items -> create_item, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|(m, r, f)| m == "GET" && r == "/users/<int:user_id>" && f == "get_user"),
        "expected GET /users/<int:user_id> -> get_user, got: {eps:?}"
    );
}

#[test]
fn django_urlpatterns_extracts_endpoints_and_handlers() {
    let ws = TempWorkspace::new("py_django");
    ws.write("requirements.txt", "django>=5.0.0\n");
    ws.write(
        "urls.py",
        r#"from django.urls import path, re_path

def order_list(request):
    pass

class UserDetailView:
    @classmethod
    def as_view(cls):
        pass

urlpatterns = [
    path('api/v1/orders/', order_list),
    path('users/<int:id>/', UserDetailView.as_view()),
    re_path(r'^items/(?P<id>[0-9]+)/$', order_list),
]
"#,
    );

    let store = ws.scan();
    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, '')",
    );
    assert!(
        eps.iter().any(|(m, r)| m == "GET" && r.trim_end_matches('/') == "/api/v1/orders"),
        "expected GET /api/v1/orders, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|(m, r)| m == "GET" && r.trim_end_matches('/') == "/users/<int:id>"),
        "expected GET /users/<int:id>, got: {eps:?}"
    );
    assert!(
        eps.iter().any(|(_, r)| r.contains("items/")),
        "expected items/ endpoint from re_path, got: {eps:?}"
    );

    let triggers = query_pairs(
        &store,
        "MATCH (e:Endpoint)-[:TRIGGERS|CALLS]->(t) RETURN coalesce(e.route, ''), t.name",
    );
    assert!(
        triggers.iter().any(|(r, t)| r.contains("orders") && t == "order_list"),
        "expected /api/v1/orders/ -> order_list link, got: {triggers:?}"
    );
    assert!(
        triggers.iter().any(|(r, t)| r.contains("users") && t.contains("UserDetailView")),
        "expected /users/<int:id>/ -> UserDetailView link, got: {triggers:?}"
    );
}

// ============================================================================
// PolyglotPythonCallersAndDepsRegressionTests.cs (3 tests)
// ============================================================================

fn build_polyglot_policy_graph_workspace(tag: &str) -> TempWorkspace {
    let ws = TempWorkspace::new(tag);
    ws.write(
        "PolicyGraph/go.mod",
        r#"module github.com/acme/policy-graph

go 1.23

require github.com/jackc/pgx/v5 v5.6.0
"#,
    );
    ws.write(
        "PolicyGraph/pyproject.toml",
        r#"[project]
name = "policy-graph"
version = "0.2.0"
requires-python = ">=3.11"
dependencies = [
    "psycopg[binary]>=3.1",
    "httpx>=0.27",
    "google-genai>=1.0; python_version >= '3.11'",
]

[project.optional-dependencies]
dev = [
    "pytest>=8.0",
]
"#,
    );
    ws.write(
        "PolicyGraph/cmd/server/main.go",
        r#"package main

func main() {
}
"#,
    );
    ws.write(
        "PolicyGraph/web/package.json",
        r#"{
  "name": "web",
  "dependencies": {
    "react": "^19.0.0"
  }
}
"#,
    );
    ws.write("PolicyGraph/web/tsconfig.json", "{}");
    ws.write(
        "PolicyGraph/web/src/components/SettingsView.tsx",
        r#"export function SettingsView() {
  async function load() {
    return true;
  }
  void load();
  return null;
}
"#,
    );
    ws.write(
        "PolicyGraph/web/src/components/StatisticsView.tsx",
        r#"export function StatisticsView() {
  const load = () => 42;
  load();
  return null;
}
"#,
    );
    ws.write(
        "PolicyGraph/scripts/entity_normalizer.py",
        r#"class EntityNormalizer:
    def load(self) -> None:
        pass

    def resolve(self, raw_name: str) -> str:
        return raw_name.strip().lower()
"#,
    );
    ws.write(
        "PolicyGraph/scripts/build_canonical_seed.py",
        r#"import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
with open(ROOT / "seed.json", "r", encoding="utf-8") as fh:
    DATA = json.load(fh)
"#,
    );
    ws.write(
        "PolicyGraph/scripts/fetch_confluence.py",
        r#"from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
"#,
    );
    ws.write(
        "PolicyGraph/scripts/normalize_entities.py",
        r#"from entity_normalizer import EntityNormalizer

def run_normalization(raw: str) -> str:
    norm = EntityNormalizer()
    norm.load()
    return norm.resolve(raw)
"#,
    );
    ws.write(
        "PolicyGraph/scripts/graph_writer.py",
        r#"def parse_as_of_utc(raw: str) -> str:
    return raw

class BitemporalGraphWriter:
    def __init__(self, conn) -> None:
        self.conn = conn

    def write_nodes(self, rows: list) -> int:
        return len(rows)
"#,
    );
    ws.write(
        "PolicyGraph/scripts/ingest_building_blocks.py",
        r#"def ingest_blocks(pcon) -> int:
    from graph_writer import BitemporalGraphWriter, parse_as_of_utc

    ts = parse_as_of_utc("2026-01-01T00:00:00Z")
    writer = BitemporalGraphWriter(pcon)
    return writer.write_nodes([ts])
"#,
    );
    ws
}

#[test]
fn get_callers_entity_normalizer_excludes_unscoped_module_init_and_cross_language_typescript_calls() {
    let ws = build_polyglot_policy_graph_workspace("polyglot_callers_norm");
    let store = ws.scan();
    let svc = AnalysisService::new(&store);
    let report = svc
        .callers("EntityNormalizer", true, 100)
        .expect("callers EntityNormalizer");

    let caller_names: Vec<&str> = report.callers.iter().map(|c| c.caller_name.as_str()).collect();
    let caller_files: Vec<&str> = report.callers.iter().map(|c| c.location.as_str()).collect();

    assert!(
        caller_names.contains(&"run_normalization"),
        "expected run_normalization caller, got: {:?}",
        report.callers
    );
    assert!(
        caller_files.iter().any(|f| f.contains("scripts/normalize_entities.py")),
        "expected scripts/normalize_entities.py caller, got: {:?}",
        report.callers
    );
    assert!(
        !caller_files.iter().any(|f| f.contains("build_canonical_seed.py")),
        "unexpected build_canonical_seed.py caller: {:?}",
        report.callers
    );
    assert!(
        !caller_files.iter().any(|f| f.contains("fetch_confluence.py")),
        "unexpected fetch_confluence.py caller: {:?}",
        report.callers
    );
    assert!(
        !caller_names.iter().any(|n| n.contains("<module_init>")),
        "unexpected <module_init> caller: {:?}",
        report.callers
    );
    assert!(
        !caller_files.iter().any(|f| f.contains("SettingsView") || f.contains("StatisticsView")),
        "unexpected TypeScript caller: {:?}",
        report.callers
    );
}

#[test]
fn get_callers_bitemporal_graph_writer_finds_function_scoped_python_import_and_instantiation() {
    let ws = build_polyglot_policy_graph_workspace("polyglot_callers_writer");
    let store = ws.scan();
    let svc = AnalysisService::new(&store);

    let class_callers = svc
        .callers("BitemporalGraphWriter", true, 100)
        .expect("callers BitemporalGraphWriter");
    assert!(
        class_callers.callers.iter().any(|c| c.caller_name == "ingest_blocks"),
        "expected ingest_blocks caller for BitemporalGraphWriter, got: {:?}",
        class_callers.callers
    );
    assert!(
        class_callers
            .callers
            .iter()
            .any(|c| c.location.contains("scripts/ingest_building_blocks.py")),
        "expected scripts/ingest_building_blocks.py, got: {:?}",
        class_callers.callers
    );

    let method_callers = svc
        .callers("BitemporalGraphWriter.write_nodes", true, 100)
        .expect("callers BitemporalGraphWriter.write_nodes");
    assert!(
        method_callers.callers.iter().any(|c| c.caller_name == "ingest_blocks"),
        "expected ingest_blocks caller for BitemporalGraphWriter.write_nodes, got: {:?}",
        method_callers.callers
    );

    let helper_callers = svc
        .callers("parse_as_of_utc", true, 100)
        .expect("callers parse_as_of_utc");
    assert!(
        helper_callers.callers.iter().any(|c| c.caller_name == "ingest_blocks"),
        "expected ingest_blocks caller for parse_as_of_utc, got: {:?}",
        helper_callers.callers
    );
}

#[test]
fn get_project_dependencies_polyglot_root_pyproject_toml_finds_policy_graph_and_pep621_packages() {
    let ws = build_polyglot_policy_graph_workspace("polyglot_deps");
    let store = ws.scan();
    let svc = AnalysisService::new(&store);
    let report = svc
        .project_dependencies(Some("policy-graph"), DependencyScope::All, 100)
        .expect("project_dependencies");

    assert!(
        !report.projects.is_empty(),
        "expected policy-graph project in dependencies report"
    );
    let pkg_names: Vec<&str> = report
        .edges
        .iter()
        .map(|e| e.dependency.as_str())
        .collect();
    assert!(
        pkg_names.iter().any(|n| n.contains("psycopg")),
        "expected psycopg[binary], got: {pkg_names:?}"
    );
    assert!(pkg_names.contains(&"httpx"), "expected httpx, got: {pkg_names:?}");
    assert!(pkg_names.contains(&"google-genai"), "expected google-genai, got: {pkg_names:?}");
    assert!(pkg_names.contains(&"pytest"), "expected pytest, got: {pkg_names:?}");
}

// ============================================================================
// PythonAndTerraformGrammarRegressionTests.cs (4 tests)
// ============================================================================

#[test]
fn python_parser_pep758_unparenthesized_except_and_except_star_produces_zero_diagnostics() {
    let source = r#"async def verify_live_publication(collection, realm_id: str, envelope):
    for attempt in range(3):
        try:
            return await verify_publication(collection, realm_id, envelope)
        except PyMongoError, ConnectionError, TimeoutError:
            if attempt < 2:
                await asyncio.sleep(0.05)
    return None


def authorize():
    try:
        do_work()
    except KeyError, TypeError, ValueError, UnicodeError, RecursionError, OverflowError:
        fallback()


def handle_groups():
    try:
        run_tasks()
    except* OSError, TimeoutError,:
        recover()
"#;

    let (arena, root) = PythonParser
        .parse_to_uast(&ParseContext::new("auth.py", source))
        .expect("parse auth.py");
    assert!(arena.get(root).is_some());

    let ws = TempWorkspace::new("py_pep758");
    ws.write("pyproject.toml", "[project]\nname = \"pep758\"\nversion = \"0.1.0\"\n");
    ws.write("auth.py", source);
    let store = ws.scan();
    let issues = query_pairs(
        &store,
        "MATCH (i:ScanIssue) RETURN coalesce(i.path, ''), coalesce(i.message, '')",
    );
    assert!(
        issues.is_empty(),
        "PEP 758 except/except* must produce 0 ScanIssues, got: {issues:?}"
    );
}

#[test]
fn python_parser_pep646_starred_expression_inside_subscript_produces_zero_diagnostics() {
    let source = r#"import numpy as np
import pandas as pd

def build_frame():
    return pd.DataFrame(
        {
            "days": np.r_[
                *[
                    range(1, 19)
                    for customer in range(4)
                    for year in [2018, 2019, 2020, 2021, 2022]
                ]
            ],
        }
    )
"#;

    let (arena, root) = PythonParser
        .parse_to_uast(&ParseContext::new("frame.py", source))
        .expect("parse frame.py");
    assert!(arena.get(root).is_some());

    let ws = TempWorkspace::new("py_pep646");
    ws.write("pyproject.toml", "[project]\nname = \"pep646\"\nversion = \"0.1.0\"\n");
    ws.write("frame.py", source);
    let store = ws.scan();
    let issues = query_pairs(
        &store,
        "MATCH (i:ScanIssue) RETURN coalesce(i.path, ''), coalesce(i.message, '')",
    );
    assert!(
        issues.is_empty(),
        "PEP 646 starred expression inside subscript must produce 0 ScanIssues, got: {issues:?}"
    );
}

#[test]
fn hcl_parser_multiline_tuple_and_for_comprehension_binary_continuations_produces_zero_diagnostics() {
    let repro1 = r#"run "test_remotes" {
  assert {
    condition = output.remote_repository_keys_by_service["TOS"]["gradle"] == [
      "transportation-optimization-service-gdlcentral-remote",
      "transportation-optimization-service-gdlcflt-remote",
      ] && output.virtual_remote_repository_keys_by_service["TOS"]["gradle"] == [
      "transportation-optimization-service-gdlcentral-remote",
      "transportation-optimization-service-gdlcflt-remote",
    ] && artifactory_remote_gradle_repository.service["TOS|gradle|maven-central"].key == "transportation-optimization-service-gdlcentral-remote"
    error_message = "Gradle remotes must match."
  }
}
"#;
    let repro2 = r#"run "test_policies" {
  assert {
    condition = toset([
      for policy in xray_watch.service_policy["Checkout-Service|high_medium"].assigned_policy : policy.name
      ]) == toset([
      "global-remotes-malicious-watch",
      "global-remotes-critical-watch",
      "global-remotes-high-watch",
      "global-remotes-medium-watch",
    ])
    error_message = "Watch policies must match."
  }
}
"#;

    let (a1, r1) = TerraformParser
        .parse_to_uast(&ParseContext::new("remotes.tftest.hcl", repro1))
        .expect("parse remotes.tftest.hcl");
    assert!(a1.get(r1).is_some());
    let (a2, r2) = TerraformParser
        .parse_to_uast(&ParseContext::new("policies.tftest.hcl", repro2))
        .expect("parse policies.tftest.hcl");
    assert!(a2.get(r2).is_some());

    let ws = TempWorkspace::new("hcl_repro");
    ws.write("main.tf", "resource \"artifactory_remote_gradle_repository\" \"service\" {\n  key = \"k\"\n}\n");
    ws.write("tests/remotes.tftest.hcl", repro1);
    ws.write("tests/policies.tftest.hcl", repro2);
    let store = ws.scan();
    let issues = query_pairs(
        &store,
        "MATCH (i:ScanIssue) RETURN coalesce(i.path, ''), coalesce(i.message, '')",
    );
    assert!(
        issues.is_empty(),
        "HCL multiline tuple/for-comprehension must produce 0 ScanIssues, got: {issues:?}"
    );
}

#[test]
fn workspace_index_and_doctor_all_three_multi_repo_grammar_repros_produce_zero_scan_issues() {
    let ws = TempWorkspace::new("grammar_repro_all");
    ws.write(
        "py_service/pyproject.toml",
        r#"[project]
name = "py-service"
version = "0.1.0"
"#,
    );
    ws.write(
        "py_service/service.py",
        r#"import numpy as np
import pandas as pd

async def verify_live_publication(collection, realm_id: str, envelope):
    for attempt in range(3):
        try:
            return await verify_publication(collection, realm_id, envelope)
        except PyMongoError, ConnectionError, TimeoutError:
            if attempt < 2:
                await asyncio.sleep(0.05)
    return None

def build_frame():
    return pd.DataFrame(
        {
            "days": np.r_[
                *[
                    range(1, 19)
                    for customer in range(4)
                    for year in [2018, 2019, 2020, 2021, 2022]
                ]
            ],
        }
    )
"#,
    );
    ws.write(
        "tf_infra/main.tf",
        r#"resource "artifactory_remote_gradle_repository" "service" {
  key = "transportation-optimization-service-gdlcentral-remote"
}
"#,
    );
    ws.write(
        "tf_infra/tests/suite.tftest.hcl",
        r#"run "test_remotes" {
  assert {
    condition = output.remote_repository_keys_by_service["TOS"]["gradle"] == [
      "transportation-optimization-service-gdlcentral-remote",
      "transportation-optimization-service-gdlcflt-remote",
      ] && output.virtual_remote_repository_keys_by_service["TOS"]["gradle"] == [
      "transportation-optimization-service-gdlcentral-remote",
      "transportation-optimization-service-gdlcflt-remote",
    ] && artifactory_remote_gradle_repository.service["TOS|gradle|maven-central"].key == "transportation-optimization-service-gdlcentral-remote"
    error_message = "Gradle remotes must match."
  }
}

run "test_policies" {
  assert {
    condition = toset([
      for policy in xray_watch.service_policy["Checkout-Service|high_medium"].assigned_policy : policy.name
      ]) == toset([
      "global-remotes-malicious-watch",
      "global-remotes-critical-watch",
      "global-remotes-high-watch",
      "global-remotes-medium-watch",
    ])
    error_message = "Watch policies must match."
  }
}
"#,
    );

    let store = ws.scan();
    let issues = query_pairs(
        &store,
        "MATCH (i:ScanIssue) RETURN coalesce(i.path, ''), coalesce(i.message, '')",
    );
    assert!(
        issues.is_empty(),
        "expected 0 ScanIssues across Python + Terraform grammar repros, got: {issues:?}"
    );

    let fns = query_strings(&store, "MATCH (f:Function) RETURN f.name");
    assert!(fns.contains(&"verify_live_publication".to_string()), "fns={fns:?}");
    assert!(fns.contains(&"build_frame".to_string()), "fns={fns:?}");
}

#[test]
fn legacy_python2_cgi_pygresql_sql_templates_dict_dispatch_and_builtin_precision() {
    let ws = TempWorkspace::new("py2_cgi_pygresql_e2e");
    ws.write("requirements.txt", "PyGreSQL==5.2\nredis==3.5\n");
    ws.write(
        "db_layer.py",
        r#"import pg

class AppDB(pg.DB):
    def fetch_orders(self, sql):
        return self.query(sql)

    def log_audit(self, payload):
        self.insert("audit_log", payload)
"#,
    );
    ws.write(
        "cache_layer.py",
        r#"import redis

r = redis.Redis(host="localhost")

def get_session(key):
    return r.get(key)
"#,
    );
    ws.write(
        "unrelated.py",
        r#"class FakeDevice:
    def open(self, path):
        return path

    def type(self, obj):
        return str(obj)

    def get(self, key):
        return key

    def run_job(self, job_id):
        return job_id
"#,
    );
    ws.write(
        "page_orders.py",
        r#"#!/usr/bin/env python
import cgi
from db_layer import AppDB
from unrelated import FakeDevice

def handle_step1(db, uid):
    db.fetch_orders("SELECT * FROM orders WHERE id = %s" % uid)
    db.fetch_orders("SELECT * FROM customers WHERE id = " + str(uid))
    db.fetch_orders("UPDATE invoices SET paid = 1 WHERE id = {}".format(uid))
    q = "SELECT * FROM shipments"
    q += " WHERE order_id = %s" % uid
    db.fetch_orders(q)
    db.fetch_orders(u"SELECT * FROM line_items WHERE id = %s" % uid)

def handle_step2(params):
    fh = open("/tmp/orders.log")
    t = type(params)
    local_map = {"a": 1}
    v1 = local_map.get("a")
    v2 = params.get("level")
    return (fh, t, v1, v2)

def dispatch_request(level, db, uid, params):
    steps = {
        1: handle_step1,
        2: handle_step2,
    }
    steps.get(level)(db, uid)
    svc = FakeDevice()
    getattr(svc, "run_job")(uid)

form = cgi.FieldStorage()
print("Content-Type: text/html\n")
dispatch_request(1, AppDB(), 42, form)
"#,
    );

    let store = ws.scan();

    // 1. All dynamic SQL forms (%, +, .format, +=, u"...", pg.DB.insert) extract concrete tables.
    let tables = query_strings(&store, "MATCH (t:Table) RETURN DISTINCT t.name");
    for expected in [
        "orders",
        "customers",
        "invoices",
        "shipments",
        "line_items",
        "audit_log",
    ] {
        assert!(
            tables.iter().any(|t| t == expected),
            "expected SQL table `{expected}` to be extracted; got tables={tables:?}"
        );
    }

    // 2. PyGreSQL PostgreSQL DB is detected and owns SQL tables; Redis NEVER owns SQL tables.
    let db_table_links = query_pairs(
        &store,
        "MATCH (db:Database)-[:CONTAINS]->(:DbSchema)-[:CONTAINS]->(t:Table) RETURN db.name, t.name",
    );
    assert!(
        db_table_links.iter().any(|(db, t)| db == "postgres" && t == "orders"),
        "expected `orders` under `postgres` DB; got db_table_links={db_table_links:?}"
    );
    assert!(
        db_table_links.iter().any(|(db, t)| db == "postgres" && t == "audit_log"),
        "expected `audit_log` under `postgres` DB; got db_table_links={db_table_links:?}"
    );
    assert!(
        !db_table_links.iter().any(|(db, _)| db.eq_ignore_ascii_case("redis")),
        "SQL tables must NEVER be attributed to Redis; got db_table_links={db_table_links:?}"
    );

    // 3. CGI script is detected as an EntryPoint (cgi-script) and HTTP Endpoint (python-cgi).
    let eps = query_pairs(
        &store,
        "MATCH (:Project)-[:HAS_ENTRYPOINT]->(ep:EntryPoint)-[:DECLARED_IN]->(f:File) WHERE f.name = 'page_orders.py' RETURN ep.kind, ep.name",
    );
    assert!(
        eps.iter().any(|(k, _)| k == "cgi-script"),
        "expected cgi-script EntryPoint for page_orders.py; got eps={eps:?}"
    );
    let http_eps = query_pairs(
        &store,
        "MATCH (ep:Endpoint)-[:DECLARED_IN]->(f:File) WHERE f.name = 'page_orders.py' RETURN coalesce(ep.framework, ''), ep.route",
    );
    assert!(
        http_eps.iter().any(|(fw, _)| fw == "python-cgi"),
        "expected python-cgi Endpoint for page_orders.py; got http_eps={http_eps:?}"
    );

    // 4. Dict-based dispatch (`steps.get(level)(...)`) and static `getattr(svc, "run_job")(...)`
    //    link callers to handlers as dynamic calls.
    let dyn_calls = query_pairs(
        &store,
        "MATCH (src:Function)-[r:CALLS]->(dst:Function) WHERE src.name = 'dispatch_request' AND coalesce(r.is_dynamic, false) RETURN dst.name, coalesce(r.is_dynamic, false)",
    );
    assert!(
        dyn_calls.iter().any(|(d, _)| d == "handle_step1"),
        "expected dynamic call dispatch_request -> handle_step1; got {dyn_calls:?}"
    );
    assert!(
        dyn_calls.iter().any(|(d, _)| d == "handle_step2"),
        "expected dynamic call dispatch_request -> handle_step2; got {dyn_calls:?}"
    );
    assert!(
        dyn_calls.iter().any(|(d, _)| d == "run_job"),
        "expected dynamic getattr call dispatch_request -> FakeDevice.run_job; got {dyn_calls:?}"
    );

    // 5. Builtin `open()`, `type()`, local dict `local_map.get()`, and param `params.get()` must
    //    NEVER link to `FakeDevice.open` / `FakeDevice.type` / `FakeDevice.get`.
    let false_links = query_pairs(
        &store,
        "MATCH (src:Function)-[:CALLS]->(dst:Function) WHERE src.name = 'handle_step2' RETURN src.name, dst.name",
    );
    assert!(
        false_links.is_empty(),
        "builtins and dict.get() in handle_step2 must not link to unrelated methods; got {false_links:?}"
    );
}

#[test]
fn unrecognized_sql_driver_with_redis_never_attributes_sql_tables_to_redis() {
    let ws = TempWorkspace::new("py_redis_unknown_sql_driver");
    ws.write("requirements.txt", "redis==5.0\n");
    ws.write(
        "cache.py",
        r#"import redis
r = redis.Redis()
def read_cache(k):
    return r.get(k)
"#,
    );
    ws.write(
        "legacy_db.py",
        r#"import proprietary_sql_driver

def load_accounts(uid):
    return proprietary_sql_driver.run("SELECT * FROM legacy_accounts WHERE id = %s" % uid)
"#,
    );

    let store = ws.scan();
    let db_table_links = query_pairs(
        &store,
        "MATCH (db:Database)-[:CONTAINS]->(:DbSchema)-[:CONTAINS]->(t:Table) RETURN db.name, t.name",
    );
    assert!(
        !db_table_links.iter().any(|(db, _)| db.eq_ignore_ascii_case("redis")),
        "SQL tables must NEVER be attributed to Redis when the SQL driver is unrecognized; got {db_table_links:?}"
    );
    assert!(
        db_table_links.iter().any(|(_, t)| t == "legacy_accounts"),
        "expected legacy_accounts under a generic SQL database (not Redis); got {db_table_links:?}"
    );
}

#[test]
fn multi_db_sql_tables_attributed_by_call_chain_and_driver_evidence() {
    let ws = TempWorkspace::new("py_multi_db_evidence");
    ws.write("requirements.txt", "PyGreSQL==5.2\nclickhouse-connect==0.7\nredis==5.0\n");
    ws.write(
        "pg_wrapper.py",
        r#"import pg
conn = pg.DB()
def run_pg_sql(sql):
    return conn.query(sql)
"#,
    );
    ws.write(
        "ch_wrapper.py",
        r#"import clickhouse_connect
ch = clickhouse_connect.get_client()
def run_ch_sql(sql):
    return ch.query(sql)
"#,
    );
    ws.write(
        "cache.py",
        r#"import redis
r = redis.Redis()
def get_cached(k):
    return r.get(k)
"#,
    );
    ws.write(
        "service.py",
        r#"from pg_wrapper import run_pg_sql
from ch_wrapper import run_ch_sql

def load_bills(bid):
    return run_pg_sql("SELECT * FROM billing_ledger WHERE id = %s" % bid)

def load_events(eid):
    return run_ch_sql("SELECT * FROM click_events WHERE id = %s" % eid)
"#,
    );

    let store = ws.scan();
    let db_table_links = query_pairs(
        &store,
        "MATCH (db:Database)-[:CONTAINS]->(:DbSchema)-[:CONTAINS]->(t:Table) RETURN db.name, t.name",
    );
    assert!(
        db_table_links.iter().any(|(db, t)| db.to_ascii_lowercase().contains("postgres") && t == "billing_ledger"),
        "expected billing_ledger traced via run_pg_sql -> postgres; got {db_table_links:?}"
    );
    assert!(
        db_table_links.iter().any(|(db, t)| db.to_ascii_lowercase().contains("clickhouse") && t == "click_events"),
        "expected click_events traced via run_ch_sql -> clickhouse; got {db_table_links:?}"
    );
    assert!(
        !db_table_links.iter().any(|(db, _)| db.eq_ignore_ascii_case("redis")),
        "Redis must never own SQL tables in multi-DB project; got {db_table_links:?}"
    );
}

#[test]
fn python_is_not_none_guard_keeps_the_receiver_type_of_calls_in_the_branch() {
    let ws = TempWorkspace::new("none_guard");
    ws.write("pyproject.toml", "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n");
    ws.write(
        "shop.py",
        r#"
class StockService:
    def refresh(self) -> None:
        pass


def truthy(stock: StockService) -> None:
    if stock:
        stock.refresh()


def guarded(stock: StockService) -> None:
    if stock is not None:
        stock.refresh()
"#,
    );

    let calls = query_pairs(&ws.scan(), "MATCH (a)-[:CALLS]->(b) RETURN a.name, b.name");

    for caller in ["truthy", "guarded"] {
        assert!(
            calls.contains(&(caller.to_string(), "refresh".to_string())),
            "missing {caller} -> refresh in {calls:?}"
        );
    }
}
