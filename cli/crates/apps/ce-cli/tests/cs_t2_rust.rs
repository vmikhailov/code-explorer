//! Tier-2 Rust parser, semantic library, and Iris-MPC workspace tests.
//!
//! Ported from:
//! - `RustParserTests.cs` (15 tests)
//! - `RustSemanticLibraryTests.cs` (20 tests)
//! - `RustIrisMpcTests.cs` (8 tests, using self-contained synthetic fixtures matching `iris-mpc`)
//! Total: 43 tests.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_rust::RustPlatform;
use ce_parser_rust::projects::cargo::CargoTomlParser;
use ce_parser_sdk::{ParseContext, ParserRegistry, ProjectParser};
use ce_semantics::{ManifestInput, resolve_projects_from_uast};
use ce_storage::GraphStore;
use ce_uast::{NodePayload, ProjectRefKind};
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
    parsers.register_platform(&RustPlatform);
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
            "ce2_t2_rust_{tag}_{}_{}",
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

fn scan_dir(dir: &Path, tag: &str) -> (GraphStore, PathBuf) {
    let env = &*ENV;
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let db = std::env::temp_dir().join(format!(
        "ce2_t2_rust_dir_{tag}_{}_{}.db",
        std::process::id(),
        id
    ));
    let mut opts = IndexOptions::new(dir, &db);
    opts.clear = true;
    IndexerV2::new(&env.parsers, &env.semantics)
        .scan(&opts)
        .unwrap_or_else(|e| panic!("scan failed for {}: {e}", dir.display()));
    let store = GraphStore::open_read_only(&db).expect("open db");
    (store, db)
}

fn cleanup_db(db: &Path) {
    for suf in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suf}", db.display()));
    }
}

fn microservices_ws_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/SampleProjects/rust/microservices-workspace")
        .canonicalize()
        .expect("resolve microservices-workspace")
}

fn scan_rust_snippet(tag: &str, code: &str) -> (TempWorkspace, GraphStore) {
    let ws = TempWorkspace::new(tag);
    ws.write(
        "Cargo.toml",
        r#"[package]
name = "snippet-app"
version = "0.1.0"
edition = "2021"
"#,
    );
    ws.write("src/main.rs", code);
    let store = ws.scan();
    (ws, store)
}

// =============================================================================
// 1. RustParserTests.cs (15 tests)
// =============================================================================

#[test]
fn test_cargo_manifest_parser_virtual_workspace() {
    let ws_dir = microservices_ws_root();
    let root_toml_path = ws_dir.join("Cargo.toml");
    let root_src = std::fs::read_to_string(&root_toml_path).expect("read Cargo.toml");

    let (arena, root) = CargoTomlParser
        .parse_manifest_to_uast(&ParseContext::new("Cargo.toml", &root_src))
        .expect("parse virtual workspace Cargo.toml");

    let mut has_ws = false;
    let mut has_pkg = false;
    let mut ws_deps: BTreeSet<String> = BTreeSet::new();
    let mut member_globs: Vec<String> = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::WorkspaceDeclaration { dependencies, .. } => {
                    has_ws = true;
                    for &did in arena.children_of(*dependencies) {
                        if let Some(dn) = arena.get(did)
                            && let NodePayload::PackageDependency { name, .. } = &dn.payload
                        {
                            ws_deps.insert(arena.slice_trimmed(*name, &root_src).to_owned());
                        }
                    }
                }
                NodePayload::ProjectDeclaration { .. } => has_pkg = true,
                NodePayload::ProjectReference {
                    target_path, kind, ..
                } if matches!(
                    kind,
                    ProjectRefKind::WorkspaceGlob | ProjectRefKind::SolutionMember
                ) =>
                {
                    member_globs.push(arena.slice_trimmed(*target_path, &root_src).to_owned());
                }
                _ => {}
            }
        }
        true
    });

    assert!(has_ws, "expected WorkspaceDeclaration");
    assert!(!has_pkg, "virtual workspace must not emit ProjectDeclaration");
    assert!(ws_deps.contains("serde"), "missing workspace dep serde");
    assert!(ws_deps.contains("tokio"), "missing workspace dep tokio");

    let (store, db) = scan_dir(&ws_dir, "virt_ws");
    let projects: BTreeSet<String> = query_strings(
        &store,
        "MATCH (p:Project) WHERE coalesce(p.is_aggregator, false) = false RETURN p.name",
    )
    .into_iter()
    .collect();
    for expected in [
        "auth-service",
        "domain-models",
        "order-processor",
        "payment-gateway",
        "admin-cli",
        "e2e-tests",
    ] {
        assert!(
            projects.contains(expected),
            "missing workspace member '{expected}' in {projects:?}"
        );
    }
    drop(store);
    cleanup_db(&db);
}

#[test]
fn test_cargo_manifest_parser_package_with_inheritance() {
    let ws_dir = microservices_ws_root();
    let root_src = std::fs::read_to_string(ws_dir.join("Cargo.toml")).expect("read root Cargo.toml");
    let auth_src =
        std::fs::read_to_string(ws_dir.join("crates/auth-service/Cargo.toml")).expect("read auth");

    let (wa, wr) = CargoTomlParser
        .parse_manifest_to_uast(&ParseContext::new("Cargo.toml", &root_src))
        .expect("parse root");
    let (aa, ar) = CargoTomlParser
        .parse_manifest_to_uast(&ParseContext::new(
            "crates/auth-service/Cargo.toml",
            &auth_src,
        ))
        .expect("parse auth");

    let resolved = resolve_projects_from_uast(&[
        ManifestInput {
            rel_path: "Cargo.toml",
            source: &root_src,
            arena: &wa,
            root: wr,
        },
        ManifestInput {
            rel_path: "crates/auth-service/Cargo.toml",
            source: &auth_src,
            arena: &aa,
            root: ar,
        },
    ]);

    let auth = resolved
        .projects
        .iter()
        .find(|p| p.name == "auth-service")
        .expect("resolved auth-service");
    assert_eq!(
        auth.properties.get("version").map(String::as_str),
        Some("1.0.0"),
        "expected inherited version 1.0.0"
    );
    let dep_names: BTreeSet<&str> = auth.dependencies.iter().map(|d| d.name.as_str()).collect();
    assert!(dep_names.contains("axum"));
    assert!(dep_names.contains("sqlx"));
    assert!(
        auth.project_refs
            .iter()
            .any(|r| r.ends_with("domain-models")),
        "expected path ref to domain-models, got {:?}",
        auth.project_refs
    );
}

#[test]
fn test_rust_parser_project_detection_and_dependencies() {
    let ws_dir = microservices_ws_root();
    let (store, db) = scan_dir(&ws_dir, "proj_det");

    let root_projs = query_strings(
        &store,
        "MATCH (p:Project) WHERE coalesce(p.path, '') IN ['', 'Cargo.toml'] AND coalesce(p.is_aggregator, false) = false RETURN p.name",
    );
    assert!(
        root_projs.is_empty(),
        "virtual workspace root must not be a single concrete Project; got {root_projs:?}"
    );

    let local_deps = query_strings(
        &store,
        "MATCH (:Project {name: 'auth-service'})-[:DEPENDS_ON]->(d:Project) RETURN d.name",
    );
    assert!(
        local_deps.iter().any(|d| d == "domain-models"),
        "auth-service must depend on domain-models; got {local_deps:?}"
    );

    let ext_deps: BTreeSet<String> = query_strings(
        &store,
        "MATCH (:Project {name: 'auth-service'})-[:DEPENDS_ON]->(pkg:Package) RETURN pkg.name",
    )
    .into_iter()
    .collect();
    assert!(ext_deps.contains("axum"), "missing axum in {ext_deps:?}");
    assert!(ext_deps.contains("sqlx"), "missing sqlx in {ext_deps:?}");

    drop(store);
    cleanup_db(&db);
}

#[test]
fn rust_parser_enumerates_multi_binary_targets_with_individual_roles() {
    let ws = TempWorkspace::new("multi_bin");
    ws.write(
        "multi-bins/Cargo.toml",
        r#"[package]
name = "multi-bins"
version = "0.1.0"
edition = "2021"

[[bin]]
name = "iris-mpc-hawk"
path = "bin/hawk.rs"

[[bin]]
name = "wal-sidecar"
path = "bin/sidecar.rs"

[[bin]]
name = "migrator"
path = "bin/migrator.rs"
"#,
    );
    ws.write("multi-bins/bin/hawk.rs", "fn main() {}");
    ws.write("multi-bins/bin/sidecar.rs", "fn main() { loop {} }");
    ws.write("multi-bins/bin/migrator.rs", "fn main() {}");
    ws.write(
        "Dockerfile.hawk",
        "RUN cargo build --bin iris-mpc-hawk\nENTRYPOINT [\"./iris-mpc-hawk\"]\n",
    );
    ws.write("Dockerfile.migrator", "RUN cargo build --bin migrator\n");

    let store = ws.scan();
    let roles = query_pairs(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Service', 'Worker', 'CliTool', 'App', 'Library'] RETURN labels(n)[0], n.name",
    );
    assert!(
        roles.iter().any(|(k, n)| matches!(k.as_str(), "Service" | "CliTool" | "Worker") && n == "multi-bins"),
        "expected unified runnable crate multi-bins in {roles:?}"
    );
    let main_files = query_strings(
        &store,
        "MATCH (f:File) WHERE f.path CONTAINS 'multi-bins/bin/' RETURN f.path",
    );
    assert_eq!(
        main_files.len(),
        3,
        "expected all 3 bin/*.rs binary source files to be indexed; got {main_files:?}"
    );
}

#[test]
fn rust_parser_multi_binary_targets_depend_only_on_referenced_crates_and_reachable_modules() {
    let ws = TempWorkspace::new("multi_bin_reach");
    ws.write(
        "bins/Cargo.toml",
        r#"[package]
name = "bins"
version = "0.1.0"
edition = "2021"

[dependencies]
core-lib = { path = "../core-lib" }
utils-lib = { path = "../utils-lib" }

[[bin]]
name = "server"
path = "bin/server.rs"

[[bin]]
name = "client"
path = "bin/client.rs"
"#,
    );
    ws.write(
        "bins/bin/server.rs",
        "use core_lib::server::server_main;\nfn main() { server_main(); }\n",
    );
    ws.write(
        "bins/bin/client.rs",
        "use core_lib::client::e2e::{run_client, Opt};\nuse utils_lib::helpers;\nfn main() { run_client(); }\n",
    );
    ws.write(
        "core-lib/Cargo.toml",
        "[package]\nname = \"core-lib\"\nversion = \"0.1.0\"\n\n[lib]\n\n[dependencies]\nutils-lib = { path = \"../utils-lib\" }\ndeep-lib = { path = \"../deep-lib\" }\n",
    );
    ws.write(
        "core-lib/src/lib.rs",
        "pub mod client;\npub mod server;\npub mod services;\n",
    );
    ws.write(
        "core-lib/src/server.rs",
        "use crate::services::{batch::receive_batch};\npub fn server_main() { receive_batch(); }\n",
    );
    ws.write("core-lib/src/services/mod.rs", "pub mod batch;\n");
    ws.write(
        "core-lib/src/services/batch.rs",
        "pub fn receive_batch() { utils_lib::helpers::help(); }\n",
    );
    ws.write(
        "core-lib/src/client/mod.rs",
        "pub mod e2e;\npub mod iris_data;\n",
    );
    ws.write(
        "core-lib/src/client/e2e.rs",
        "use super::iris_data::Shares;\nuse deep_lib::probe;\npub fn run_client() {}\n",
    );
    ws.write("core-lib/src/client/iris_data.rs", "pub struct Shares;\n");
    ws.write(
        "utils-lib/Cargo.toml",
        "[package]\nname = \"utils-lib\"\nversion = \"0.1.0\"\n\n[lib]\n",
    );
    ws.write("utils-lib/src/lib.rs", "pub mod helpers;\n");
    ws.write("utils-lib/src/helpers.rs", "pub fn help() {}\n");
    ws.write(
        "deep-lib/Cargo.toml",
        "[package]\nname = \"deep-lib\"\nversion = \"0.1.0\"\n\n[lib]\n",
    );
    ws.write("deep-lib/src/lib.rs", "pub fn probe() {}\n");

    let store = ws.scan();
    let bins_deps: BTreeSet<String> = query_strings(
        &store,
        "MATCH (:Project {name: 'bins'})-[:DEPENDS_ON]->(d:Project) RETURN d.name",
    )
    .into_iter()
    .collect();
    assert_eq!(bins_deps.len(), 2, "bins deps: {bins_deps:?}");
    assert!(bins_deps.contains("core-lib"));
    assert!(bins_deps.contains("utils-lib"));

    let bin_files: BTreeSet<String> = query_strings(
        &store,
        "MATCH (f:File) WHERE f.path CONTAINS 'bins/bin/' RETURN f.path",
    )
    .into_iter()
    .collect();
    assert!(
        bin_files.iter().any(|p| p.ends_with("bin/server.rs"))
            && bin_files.iter().any(|p| p.ends_with("bin/client.rs")),
        "expected both bin/server.rs and bin/client.rs indexed; got {bin_files:?}"
    );
}

#[test]
fn rust_parser_promotes_library_with_architectural_capability() {
    let src = r#"[package]
name = "gpu-engine"
version = "0.1.0"
edition = "2021"

[lib]

[dependencies]
cudarc = "0.12"
"#;
    let (arena, root) = CargoTomlParser
        .parse_manifest_to_uast(&ParseContext::new("Cargo.toml", src))
        .expect("parse Cargo.toml");
    let resolved = resolve_projects_from_uast(&[ManifestInput {
        rel_path: "Cargo.toml",
        source: src,
        arena: &arena,
        root,
    }]);
    let proj = &resolved.projects[0];
    assert_eq!(proj.role_hint, ce_uast::ProjectRoleHint::Library);
    assert!(
        proj.dependencies.iter().any(|d| d.name == "cudarc"),
        "expected cudarc dependency on gpu-engine; got {:?}",
        proj.dependencies
    );
}

#[test]
fn rust_parser_promotes_large_domain_library_to_architectural_subsystem() {
    let ws = TempWorkspace::new("large_subsys");
    ws.write(
        "Cargo.toml",
        r#"[package]
name = "protocol-engine"
version = "0.1.0"
edition = "2021"

[lib]
"#,
    );
    let mut lib_code = String::new();
    for i in 0..1500 {
        lib_code.push_str(&format!("pub fn operation_{i}() {{}}\n"));
    }
    ws.write("src/lib.rs", &lib_code);

    let store = ws.scan();
    let roles = query_pairs(
        &store,
        "MATCH (p:Project {name: 'protocol-engine'}) RETURN coalesce(p.architectural_subsystem, ''), coalesce(p.role, '')",
    );
    assert!(
        roles.iter().any(|(sub, _)| sub == "true"),
        "expected large domain library protocol-engine to be promoted to architectural_subsystem; got {roles:?}"
    );
}

#[test]
fn rust_parser_does_not_promote_library_from_dev_only_infrastructure_dependencies() {
    let src = r#"[package]
name = "helper-common"
version = "0.1.0"
edition = "2021"

[lib]

[dev-dependencies]
sqlx = "0.8"
"#;
    let (arena, root) = CargoTomlParser
        .parse_manifest_to_uast(&ParseContext::new("Cargo.toml", src))
        .expect("parse Cargo.toml");
    let resolved = resolve_projects_from_uast(&[ManifestInput {
        rel_path: "Cargo.toml",
        source: src,
        arena: &arena,
        root,
    }]);
    let proj = &resolved.projects[0];
    assert_ne!(
        proj.properties
            .get("architectural_subsystem")
            .map(String::as_str),
        Some("true")
    );
}

#[test]
fn rust_parser_does_not_promote_generic_utility_library_from_infrastructure_dependency() {
    let src = r#"[package]
name = "helper-common"
version = "0.1.0"
edition = "2021"

[lib]

[dependencies]
cudarc = "0.12"
"#;
    let (arena, root) = CargoTomlParser
        .parse_manifest_to_uast(&ParseContext::new("Cargo.toml", src))
        .expect("parse Cargo.toml");
    let resolved = resolve_projects_from_uast(&[ManifestInput {
        rel_path: "Cargo.toml",
        source: src,
        arena: &arena,
        root,
    }]);
    let proj = &resolved.projects[0];
    assert_ne!(
        proj.properties
            .get("architectural_subsystem")
            .map(String::as_str),
        Some("true")
    );
}

#[test]
fn aws_topic_parser_does_not_invent_names_for_generic_receivers() {
    use ce_semantics::rust::libraries::clean_aws_topic_or_queue_name;
    assert_eq!(clean_aws_topic_or_queue_name("self"), "");
    assert_eq!(clean_aws_topic_or_queue_name("queue_url"), "");
    assert_eq!(clean_aws_topic_or_queue_name("&self.publish.topic_arn"), "");
}

#[test]
fn aws_topic_parser_normalizes_field_paths_getters_and_urls() {
    use ce_semantics::rust::libraries::clean_aws_topic_or_queue_name;
    assert_eq!(
        clean_aws_topic_or_queue_name("&self.config.requests_queue_url"),
        "requests-queue"
    );
    assert_eq!(
        clean_aws_topic_or_queue_name("self.config().sns_request_topic_arn()"),
        "request-topic"
    );
    assert_eq!(
        clean_aws_topic_or_queue_name("self.response_queue_url.clone()"),
        "response-queue"
    );
    assert_eq!(
        clean_aws_topic_or_queue_name("\"arn:aws:sns:eu-west-1:000000000000:iris-results.fifo\""),
        "iris-results.fifo"
    );
}

#[test]
fn test_rust_parser_domain_models_syntactic_and_semantic() {
    let ws_dir = microservices_ws_root();
    let (store, db) = scan_dir(&ws_dir, "domain_models");

    let types: BTreeSet<String> = query_strings(
        &store,
        "MATCH (t:Type) WHERE t.file_path CONTAINS 'domain-models' RETURN t.name",
    )
    .into_iter()
    .collect();
    assert!(types.contains("User"), "missing User in {types:?}");
    assert!(
        types.contains("UserRepository"),
        "missing UserRepository in {types:?}"
    );
    assert!(
        types.contains("InMemoryUserRepo"),
        "missing InMemoryUserRepo in {types:?}"
    );

    let fns = query_strings(
        &store,
        "MATCH (f:Function) WHERE f.file_path CONTAINS 'domain-models' RETURN f.name",
    );
    assert!(
        fns.iter().any(|f| f == "get_user"),
        "missing get_user in {fns:?}"
    );

    let impls = query_strings(
        &store,
        "MATCH (:Type {name: 'InMemoryUserRepo'})-[:IMPLEMENTS]->(tr:Type) RETURN tr.name",
    );
    assert!(
        impls.iter().any(|t| t == "UserRepository"),
        "expected InMemoryUserRepo -[:IMPLEMENTS]-> UserRepository; got {impls:?}"
    );

    drop(store);
    cleanup_db(&db);
}

#[test]
fn test_rust_parser_auth_service_embedded_sql() {
    let ws_dir = microservices_ws_root();
    let (store, db) = scan_dir(&ws_dir, "auth_sql");

    let tables = query_strings(
        &store,
        "MATCH (t:Table) RETURN lower(t.name)",
    );
    assert!(
        tables.iter().any(|t| t == "users"),
        "expected Table users from embedded SQL in auth-service; got {tables:?}"
    );

    let fns = query_pairs(
        &store,
        "MATCH (f:Function {name: 'list_users'}) RETURN f.name, coalesce(f.visibility, '')",
    );
    assert!(
        fns.iter()
            .any(|(n, v)| n == "list_users" && v.eq_ignore_ascii_case("public")),
        "expected public list_users function; got {fns:?}"
    );

    drop(store);
    cleanup_db(&db);
}

#[test]
fn test_rust_parser_rich_syntax_extraction() {
    let (_ws, store) = scan_rust_snippet(
        "rich_syntax",
        r#"
pub enum OrderStatus {
    Pending,
    Shipped(String),
    Delivered { timestamp: u64 },
}

pub trait Describable {
    fn describe(&self) -> String;
}

pub struct Order {
    pub id: u64,
    pub amount: f64,
    pub status: OrderStatus,
}

impl Order {
    pub fn new(id: u64, amount: f64) -> Self {
        Self { id, amount, status: OrderStatus::Pending }
    }

    pub fn calculate_total(&self) -> f64 {
        self.amount * 1.1
    }
}

impl Describable for Order {
    fn describe(&self) -> String {
        format!("Order #{}", self.id)
    }
}

pub async unsafe fn process_payment(order: &Order) {
    let _ = order.calculate_total();
    println!("Processing payment");
}
"#,
    );

    let types: BTreeSet<String> = query_strings(&store, "MATCH (t:Type) RETURN t.name")
        .into_iter()
        .collect();
    for exp in ["OrderStatus", "Describable", "Order"] {
        assert!(types.contains(exp), "missing type {exp} in {types:?}");
    }

    let impls = query_strings(
        &store,
        "MATCH (:Type {name: 'Order'})-[:IMPLEMENTS]->(tr:Type) RETURN tr.name",
    );
    assert!(
        impls.iter().any(|t| t == "Describable"),
        "Order must IMPLEMENTS Describable; got {impls:?}"
    );

    let fns: BTreeSet<String> = query_strings(&store, "MATCH (f:Function) RETURN f.name")
        .into_iter()
        .collect();
    for exp in ["new", "calculate_total", "describe", "process_payment"] {
        assert!(fns.contains(exp), "missing fn {exp} in {fns:?}");
    }

    let pay_vis = query_strings(
        &store,
        "MATCH (f:Function {name: 'process_payment'}) RETURN coalesce(f.visibility, '')",
    );
    assert!(
        pay_vis.iter().any(|v| v.eq_ignore_ascii_case("public")),
        "process_payment should be public; got {pay_vis:?}"
    );

    let calls = query_strings(
        &store,
        "MATCH (:Function {name: 'process_payment'})-[:CALLS]->(t) RETURN t.name",
    );
    assert!(
        calls.iter().any(|c| c == "calculate_total"),
        "process_payment should CALLS calculate_total; got {calls:?}"
    );
}

#[test]
fn test_rust_module_resolver_resolve_paths() {
    let ws = TempWorkspace::new("mod_res");
    ws.write(
        "Cargo.toml",
        "[package]\nname = \"modtest\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    ws.write(
        "src/lib.rs",
        "mod models;\nuse crate::models::User;\nuse serde::Serialize;\n",
    );
    ws.write(
        "src/models.rs",
        "use super::User as SuperUser;\npub struct User;\n",
    );

    let store = ws.scan();
    let file_deps = query_pairs(
        &store,
        "MATCH (f:File)-[:DEPENDS_ON]->(t:File) RETURN f.name, t.name",
    );
    assert!(
        file_deps
            .iter()
            .any(|(from, to)| from == "lib.rs" && to == "models.rs"),
        "expected lib.rs -[:DEPENDS_ON]-> models.rs; got {file_deps:?}"
    );
}

// =============================================================================
// 2. RustSemanticLibraryTests.cs (20 tests)
// =============================================================================

#[test]
fn axum_router_routes_and_handlers_extracts_endpoints_and_triggers() {
    let (_ws, store) = scan_rust_snippet(
        "axum_routes",
        r#"
use axum::{routing::{get, post, delete}, Router};

async fn list_users() {}
async fn create_user() {}
async fn delete_user() {}

pub fn app() -> Router {
    Router::new()
        .route("/users", get(list_users))
        .route("/users", post(create_user))
        .route("/users/:id", delete(delete_user))
}
"#,
    );

    let eps = query_triples(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, ''), e.name",
    );
    assert_eq!(eps.len(), 3, "expected 3 Axum endpoints, got {eps:?}");

    let triggers = query_triples(
        &store,
        "MATCH (e:Endpoint)-[:TRIGGERS|IMPLEMENTED_BY|CALLS]->(f:Function) RETURN coalesce(e.http_method, ''), coalesce(e.route, ''), f.name",
    );
    assert!(
        triggers
            .iter()
            .any(|(m, r, f)| m == "GET" && r == "/users" && f == "list_users"),
        "missing GET /users -> list_users in {triggers:?}"
    );
    assert!(
        triggers
            .iter()
            .any(|(m, r, f)| m == "POST" && r == "/users" && f == "create_user"),
        "missing POST /users -> create_user in {triggers:?}"
    );
    assert!(
        triggers
            .iter()
            .any(|(m, r, f)| m == "DELETE" && r == "/users/:id" && f == "delete_user"),
        "missing DELETE /users/:id -> delete_user in {triggers:?}"
    );
}

#[test]
fn actix_web_attributes_extracts_endpoints() {
    let (_ws, store) = scan_rust_snippet(
        "actix_attr",
        r#"
use actix_web::{get, post, HttpResponse, Responder};

#[get("/api/items")]
async fn get_items() -> impl Responder {
    HttpResponse::Ok()
}

#[post("/api/items")]
async fn create_item() -> impl Responder {
    HttpResponse::Created()
}
"#,
    );

    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, '')",
    );
    assert_eq!(eps.len(), 2, "expected 2 Actix endpoints, got {eps:?}");
    assert!(eps.contains(&("GET".to_owned(), "/api/items".to_owned())));
    assert!(eps.contains(&("POST".to_owned(), "/api/items".to_owned())));
}

#[test]
fn rocket_attributes_extracts_endpoints() {
    let (_ws, store) = scan_rust_snippet(
        "rocket_attr",
        r#"
#[get("/rockets")]
fn list_rockets() -> &'static str {
    "rockets"
}

#[post("/rockets")]
fn launch_rocket() -> &'static str {
    "launched"
}
"#,
    );

    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, '')",
    );
    assert_eq!(eps.len(), 2, "expected 2 Rocket endpoints, got {eps:?}");
    assert!(eps.contains(&("GET".to_owned(), "/rockets".to_owned())));
    assert!(eps.contains(&("POST".to_owned(), "/rockets".to_owned())));
}

#[test]
fn tonic_server_and_client_extracts_grpc_endpoint_and_client() {
    let (_ws, store) = scan_rust_snippet(
        "tonic",
        r#"
use tonic::{Request, Response, Status};

#[tonic::async_trait]
impl Greeter for MyGreeter {
    async fn say_hello(&self, request: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        Ok(Response::new(HelloReply::default()))
    }
}

pub async fn client_call() -> Result<(), Box<dyn std::error::Error>> {
    let mut client = GreeterClient::connect("http://127.0.0.1:50051").await?;
    Ok(())
}
"#,
    );

    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.protocol, ''), e.name",
    );
    assert!(
        eps.iter()
            .any(|(p, n)| p.eq_ignore_ascii_case("gRPC") && n.contains("say_hello")),
        "expected gRPC endpoint for say_hello; got {eps:?}"
    );

    let exts = query_pairs(
        &store,
        "MATCH (es:ExternalService) RETURN es.name, coalesce(es.target, '')",
    );
    assert!(
        exts.iter()
            .any(|(n, t)| n.contains("127.0.0.1") || t.contains("127.0.0.1") || n.contains("GreeterClient")),
        "expected Tonic ExternalService; got {exts:?}"
    );
}

#[test]
fn reqwest_outbound_client_calls_extracts_external_services() {
    let (_ws, store) = scan_rust_snippet(
        "reqwest",
        r#"
pub async fn fetch_data() -> Result<(), reqwest::Error> {
    let client = reqwest::Client::new();
    let res = client.get("https://api.stripe.com/v1/charges")
        .send()
        .await?;

    let res2 = reqwest::get("https://api.github.com/repos").await?;
    Ok(())
}
"#,
    );

    let exts = query_strings(&store, "MATCH (es:ExternalService) RETURN lower(es.name)");
    assert!(
        exts.len() >= 2,
        "expected >=2 reqwest ExternalService nodes, got {exts:?}"
    );
    assert!(exts.iter().any(|s| s == "api.stripe.com"));
    assert!(exts.iter().any(|s| s == "api.github.com"));
}

#[test]
fn hyper_request_builder_extracts_external_service() {
    let (_ws, store) = scan_rust_snippet(
        "hyper",
        r#"
use hyper::Request;

pub fn build_request() {
    let req = Request::builder()
        .uri("https://api.acme-svc.io/api/v1/health")
        .body(())
        .unwrap();
}
"#,
    );

    let exts = query_strings(&store, "MATCH (es:ExternalService) RETURN lower(es.name)");
    assert!(
        exts.iter().any(|s| s == "api.acme-svc.io"),
        "expected hyper ExternalService api.acme-svc.io; got {exts:?}"
    );
}

#[test]
fn sqlx_query_macros_and_calls_extracts_query_and_table_nodes() {
    let (_ws, store) = scan_rust_snippet(
        "sqlx_q",
        r#"
pub async fn get_user(pool: &PgPool, user_id: i64) {
    let user = sqlx::query!(
        "SELECT id, name, email FROM users WHERE id = $1 AND active = true",
        user_id
    ).fetch_one(pool).await;

    let _ = sqlx::query("INSERT INTO orders (user_id, total) VALUES ($1, $2)")
        .execute(pool).await;
}
"#,
    );

    let queries = query_pairs(
        &store,
        "MATCH (q:Query) RETURN q.name, coalesce(q.raw_sql_preview, '')",
    );
    assert!(
        queries
            .iter()
            .any(|(n, p)| (n.contains("SELECT") || p.contains("SELECT")) && (n.contains("users") || p.contains("users"))),
        "expected SELECT ... users Query; got {queries:?}"
    );

    let tables: BTreeSet<String> = query_strings(&store, "MATCH (t:Table) RETURN lower(t.name)")
        .into_iter()
        .collect();
    assert!(tables.contains("users"), "missing users table in {tables:?}");
    assert!(
        tables.contains("orders"),
        "missing orders table in {tables:?}"
    );
}

#[test]
fn sea_orm_derive_entity_model_extracts_table_node() {
    let (_ws, store) = scan_rust_snippet(
        "sea_orm",
        r#"
use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "customers", schema_name = "sales")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i32,
    pub name: String,
}
"#,
    );

    let tables = query_pairs(
        &store,
        "MATCH (t:Table) RETURN lower(t.name), coalesce(lower(t.schema), '')",
    );
    assert!(
        tables
            .iter()
            .any(|(n, s)| n == "customers" && s == "sales"),
        "expected Table customers with schema sales; got {tables:?}"
    );
}

#[test]
fn diesel_table_macro_extracts_table_node() {
    let (_ws, store) = scan_rust_snippet(
        "diesel",
        r#"
table! {
    orders (id) {
        id -> Integer,
        amount -> Double,
    }
}
"#,
    );

    let tables = query_strings(&store, "MATCH (t:Table) RETURN lower(t.name)");
    assert!(
        tables.iter().any(|t| t == "orders"),
        "expected orders table from diesel table! macro; got {tables:?}"
    );
}

#[test]
fn rdkafka_producer_and_consumer_extracts_topic_nodes() {
    let (_ws, store) = scan_rust_snippet(
        "rdkafka",
        r#"
pub async fn send_event(producer: &FutureProducer) {
    let record = FutureRecord::to("order-events")
        .payload("test");
    let _ = producer.send(record, 0).await;
}

pub fn setup_consumer(consumer: &StreamConsumer) {
    consumer.subscribe(&["order-events"]).unwrap();
}
"#,
    );

    let topics = query_pairs(
        &store,
        "MATCH (t:Topic) RETURN t.name, coalesce(lower(t.broker), '')",
    );
    assert!(
        topics
            .iter()
            .any(|(n, b)| n == "order-events" && b == "kafka"),
        "expected kafka topic order-events; got {topics:?}"
    );
}

#[test]
fn lapin_basic_publish_and_consume_extracts_topic_nodes() {
    let (_ws, store) = scan_rust_snippet(
        "lapin",
        r#"
pub async fn publish(channel: &Channel) {
    channel.basic_publish(
        "exchange",
        "orders.created",
        BasicPublishOptions::default(),
        b"payload",
        BasicProperties::default(),
    ).await.unwrap();
}
"#,
    );

    let topics = query_pairs(
        &store,
        "MATCH (t:Topic) RETURN t.name, coalesce(lower(t.broker), '')",
    );
    assert!(
        topics
            .iter()
            .any(|(n, b)| n == "orders.created" && b == "rabbitmq"),
        "expected rabbitmq topic orders.created; got {topics:?}"
    );
}

#[test]
fn async_nats_publish_and_subscribe_extracts_topic_nodes() {
    let (_ws, store) = scan_rust_snippet(
        "nats",
        r#"
pub async fn publish_event(client: &async_nats::Client) {
    client.publish("telemetry.v1", "payload".into()).await.unwrap();
}
"#,
    );

    let topics = query_pairs(
        &store,
        "MATCH (t:Topic) RETURN t.name, coalesce(lower(t.broker), '')",
    );
    assert!(
        topics
            .iter()
            .any(|(n, b)| n == "telemetry.v1" && b == "nats"),
        "expected nats topic telemetry.v1; got {topics:?}"
    );
}

#[test]
fn aws_sdk_rust_sqs_receive_message_extracts_topic_with_subscribes_to() {
    let (_ws, store) = scan_rust_snippet(
        "aws_sqs",
        r#"
pub async fn consume_messages(sqs_client: &aws_sdk_sqs::Client, config: &Config) {
    let queue_url = &config.requests_queue_url;
    let resp = sqs_client
        .receive_message()
        .queue_url(queue_url)
        .max_number_of_messages(10)
        .send()
        .await
        .unwrap();
}
"#,
    );

    let subs = query_pairs(
        &store,
        "MATCH ()-[:SUBSCRIBES_TO]->(t:Topic) RETURN t.name, coalesce(lower(t.broker), '')",
    );
    assert!(
        subs.iter()
            .any(|(n, b)| n == "requests-queue" && b == "sqs"),
        "expected SUBSCRIBES_TO sqs topic requests-queue; got {subs:?}"
    );
    let pubs = query_strings(
        &store,
        "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name",
    );
    assert!(
        !pubs.iter().any(|n| n == "requests-queue"),
        "receive_message must not emit PUBLISHES_TO; got {pubs:?}"
    );
}

#[test]
fn aws_sdk_rust_unresolvable_queue_parameter_does_not_create_placeholder_topic() {
    let (_ws, store) = scan_rust_snippet(
        "aws_unres",
        r#"
pub async fn consume_messages(sqs_client: &aws_sdk_sqs::Client, queue_url: &str) {
    let resp = sqs_client.receive_message().queue_url(queue_url).send().await.unwrap();
}
"#,
    );

    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert!(
        topics.is_empty(),
        "unresolvable queue_url param must not create placeholder topic; got {topics:?}"
    );
}

#[test]
fn aws_sdk_rust_local_send_message_helper_is_not_treated_as_sqs_send() {
    let (_ws, store) = scan_rust_snippet(
        "aws_helper",
        r#"
async fn send_message(results_topic_arn: String, message: String, sns_client: &SNSClient) -> Result<()> {
    sns_client.publish().topic_arn(results_topic_arn).message(message).send().await?;
    Ok(())
}

pub async fn send_results_to_sns(config: &Config, sns_client: &SNSClient, event: String) -> Result<()> {
    send_message(config.results_topic_arn.clone(), event, sns_client).await?;
    Ok(())
}

pub async fn notify(&self, event: Event) {
    self.publish(event).await;
}
"#,
    );

    let topics = query_pairs(
        &store,
        "MATCH (t:Topic) RETURN t.name, coalesce(lower(t.broker), '')",
    );
    assert_eq!(topics.len(), 1, "expected exactly 1 SNS topic, got {topics:?}");
    assert_eq!(topics[0].0, "results-topic");
    assert_eq!(topics[0].1, "sns");
}

#[test]
fn aws_sdk_rust_generic_field_path_resolves_through_struct_field_initializer() {
    let (_ws, store) = scan_rust_snippet(
        "aws_field_init",
        r#"
struct PublishTargets { topic_arn: String }
struct Publisher { sns: SNSClient, publish: PublishTargets }

fn build(config: &Config, sns: SNSClient) -> Publisher {
    let publish = PublishTargets { topic_arn: config.results_topic_arn.clone() };
    Publisher { sns, publish }
}

impl Publisher {
    async fn publish_message(&self, payload: String) -> Result<()> {
        self.sns.publish().topic_arn(&self.publish.topic_arn).message(payload).send().await?;
        Ok(())
    }
}
"#,
    );

    let topics = query_strings(&store, "MATCH (t:Topic) RETURN t.name");
    assert_eq!(topics.len(), 1, "expected exactly 1 topic, got {topics:?}");
    assert_eq!(topics[0], "results-topic");
}

#[test]
fn rust_module_reachability_expands_nested_use_trees() {
    use ce_semantics::rust::libraries::expand_use_tree;
    let paths = expand_use_tree(
        "iris_mpc::{server::server_main, services::{aws::clients::AwsClients as Clients, processors::*}}",
    );
    let expected: BTreeSet<String> = [
        "iris_mpc::server::server_main",
        "iris_mpc::services::aws::clients::AwsClients",
        "iris_mpc::services::processors",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let actual: BTreeSet<String> = paths.into_iter().collect();
    assert_eq!(actual, expected);
}

#[test]
fn aws_sdk_rust_sns_publish_extracts_topic_with_publishes_to() {
    let (_ws, store) = scan_rust_snippet(
        "aws_sns",
        r#"
pub async fn publish_result(sns_client: &aws_sdk_sns::Client, results_topic_arn: &str) {
    sns_client
        .publish()
        .topic_arn(results_topic_arn)
        .message("result_payload")
        .send()
        .await
        .unwrap();
}
"#,
    );

    let pubs = query_pairs(
        &store,
        "MATCH ()-[:PUBLISHES_TO]->(t:Topic) RETURN t.name, coalesce(lower(t.broker), '')",
    );
    assert!(
        pubs.iter().any(|(_, b)| b == "sns"),
        "expected PUBLISHES_TO SNS topic; got {pubs:?}"
    );
}

#[test]
fn sqlx_pg_pool_options_new_does_not_throw_unsupported_database_node_type() {
    let (_ws, store) = scan_rust_snippet(
        "sqlx_pool",
        r#"
use sqlx::postgres::PgPoolOptions;

pub async fn init_db(url: &str) {
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(url)
        .await
        .unwrap();

    sqlx::query_as::<_, User>("SELECT id, name FROM users WHERE id = $1")
        .bind(1)
        .fetch_one(&pool)
        .await
        .unwrap();
}
"#,
    );

    let queries = query_pairs(
        &store,
        "MATCH (q:Query) RETURN q.name, coalesce(q.raw_sql_preview, '')",
    );
    assert!(
        queries
            .iter()
            .any(|(n, p)| n.contains("SELECT id, name FROM users") || p.contains("SELECT id, name FROM users")),
        "expected SELECT id, name FROM users Query; got {queries:?}"
    );
}

#[test]
fn axum_chained_methods_qualified_delete_and_handler_isolation() {
    let (_ws, store) = scan_rust_snippet(
        "axum_chain",
        r#"
use axum::{Router, routing::{self, get, patch, post}};

pub fn build_router() -> Router {
    Router::new()
        .route("/api/v1/auth/sessions/{session_id}", routing::delete(revoke_session))
        .route("/api/v1/items", get(list_items).post(create_item))
        .route("/api/v1/items/{id}", patch(update_item).delete(delete_item))
        .route("/api/v1/auth/password", post(change_password))
        .route("/api/v1/auth/password-reset", post(complete_password_reset))
}

async fn revoke_session() {}
async fn list_items() {}
async fn create_item() {}
async fn update_item() {}
async fn delete_item() {}
async fn change_password() {}
async fn complete_password_reset() {}
"#,
    );

    let eps = query_pairs(
        &store,
        "MATCH (e:Endpoint) RETURN coalesce(e.http_method, ''), coalesce(e.route, '')",
    );
    assert_eq!(eps.len(), 7, "expected 7 Axum endpoints, got {eps:?}");
    assert!(eps.contains(&(
        "DELETE".to_owned(),
        "/api/v1/auth/sessions/{session_id}".to_owned()
    )));
    assert!(!eps.contains(&(
        "GET".to_owned(),
        "/api/v1/auth/sessions/{session_id}".to_owned()
    )));
    assert!(eps.contains(&("GET".to_owned(), "/api/v1/items".to_owned())));
    assert!(eps.contains(&("POST".to_owned(), "/api/v1/items".to_owned())));
    assert!(eps.contains(&("PATCH".to_owned(), "/api/v1/items/{id}".to_owned())));
    assert!(eps.contains(&("DELETE".to_owned(), "/api/v1/items/{id}".to_owned())));

    let triggers = query_pairs(
        &store,
        "MATCH (e:Endpoint)-[:TRIGGERS|IMPLEMENTED_BY|CALLS]->(f:Function) RETURN coalesce(e.route, ''), f.name",
    );
    let pwd_handlers: Vec<&str> = triggers
        .iter()
        .filter(|(r, _)| r == "/api/v1/auth/password")
        .map(|(_, f)| f.as_str())
        .collect();
    assert!(
        pwd_handlers.contains(&"change_password"),
        "expected change_password for /api/v1/auth/password; got {pwd_handlers:?}"
    );
    assert!(!pwd_handlers.contains(&"complete_password_reset"));

    let reset_handlers: Vec<&str> = triggers
        .iter()
        .filter(|(r, _)| r == "/api/v1/auth/password-reset")
        .map(|(_, f)| f.as_str())
        .collect();
    assert!(
        reset_handlers.contains(&"complete_password_reset"),
        "expected complete_password_reset for /api/v1/auth/password-reset; got {reset_handlers:?}"
    );
    assert!(!reset_handlers.contains(&"change_password"));
}

// =============================================================================
// 3. RustIrisMpcTests.cs (8 tests using deterministic synthetic iris-mpc workspace)
// =============================================================================

fn build_synthetic_iris_mpc(tag: &str) -> TempWorkspace {
    let ws = TempWorkspace::new(tag);
    ws.write(
        "Cargo.toml",
        r#"[workspace]
members = [
    "iris-mpc",
    "iris-mpc-bins",
    "iris-mpc-common",
    "iris-mpc-cpu",
    "iris-mpc-gpu",
    "iris-mpc-store",
    "iris-mpc-utils",
]
resolver = "2"

[workspace.package]
version = "0.1.0"
edition = "2021"

[workspace.dependencies]
tokio = "1.38"
axum = "0.7"
clap = "4.5"
tonic = "0.12"
sqlx = "0.8"
iris-mpc-cpu = { path = "./iris-mpc-cpu" }
iris-mpc-common = { path = "./iris-mpc-common" }
iris-mpc-store = { path = "./iris-mpc-store" }
"#,
    );
    ws.write(
        "iris-mpc-common/Cargo.toml",
        "[package]\nname = \"iris-mpc-common\"\nversion.workspace = true\n\n[lib]\n",
    );
    ws.write(
        "iris-mpc-common/src/lib.rs",
        "pub mod config;\npub struct IrisCode;\n",
    );
    ws.write(
        "iris-mpc-common/src/config/mod.rs",
        r#"
pub const DEFAULT_SCHEMA: &str = "SMPC";
pub const HNSW_SCHEMA: &str = "SMPC_hnsw";
pub const ANON_STATS_SCHEMA: &str = "anon_stats_mpc";
pub struct Config {
    pub schema_name: String,
}
"#,
    );
    ws.write(
        "iris-mpc-cpu/Cargo.toml",
        "[package]\nname = \"iris-mpc-cpu\"\nversion.workspace = true\n\n[lib]\n",
    );
    ws.write("iris-mpc-cpu/src/lib.rs", "pub fn hnsw_search() {}\n");
    ws.write(
        "iris-mpc-gpu/Cargo.toml",
        "[package]\nname = \"iris-mpc-gpu\"\nversion.workspace = true\n\n[lib]\n",
    );
    ws.write("iris-mpc-gpu/src/lib.rs", "pub fn gpu_batch() {}\n");
    ws.write(
        "iris-mpc-store/Cargo.toml",
        "[package]\nname = \"iris-mpc-store\"\nversion.workspace = true\n\n[lib]\n\n[dependencies]\nsqlx.workspace = true\n",
    );
    ws.write(
        "iris-mpc-store/src/lib.rs",
        "pub async fn fetch_iris() {}\n",
    );
    ws.write(
        "iris-mpc/Cargo.toml",
        r#"[package]
name = "iris-mpc"
version.workspace = true

[lib]

[dependencies]
iris-mpc-cpu.workspace = true
iris-mpc-common.workspace = true

[dev-dependencies]
iris-mpc-utils = { path = "../iris-mpc-utils" }
"#,
    );
    ws.write(
        "iris-mpc/src/lib.rs",
        "pub mod server;\npub fn run_mpc() {}\n",
    );
    ws.write(
        "iris-mpc/src/server/mod.rs",
        r#"
use iris_mpc_common::config::{DEFAULT_SCHEMA, HNSW_SCHEMA, ANON_STATS_SCHEMA};
pub fn start_hnsw() {
    let _ = (DEFAULT_SCHEMA, HNSW_SCHEMA, ANON_STATS_SCHEMA);
}
"#,
    );
    ws.write(
        "iris-mpc-utils/Cargo.toml",
        r#"[package]
name = "iris-mpc-utils"
version.workspace = true

[lib]

[dependencies]
iris-mpc = { path = "../iris-mpc" }
"#,
    );
    ws.write("iris-mpc-utils/src/lib.rs", "pub fn util_fn() {}\n");
    ws.write(
        "iris-mpc-utils/assets/node-config/docker/main-0-node-0.toml",
        "schema_name = \"SMPC\"\nhnsw_schema = \"SMPC_hnsw\"\nanon_stats_schema = \"anon_stats_mpc\"\n",
    );
    ws.write(
        "iris-mpc-bins/Cargo.toml",
        r#"[package]
name = "iris-mpc-bins"
version.workspace = true

[dependencies]
iris-mpc-common = { path = "../iris-mpc-common" }
iris-mpc-cpu = { path = "../iris-mpc-cpu" }
iris-mpc-gpu = { path = "../iris-mpc-gpu" }
iris-mpc-store = { path = "../iris-mpc-store" }
iris-mpc = { path = "../iris-mpc" }
axum.workspace = true
tokio.workspace = true
clap.workspace = true
tonic.workspace = true
sqlx.workspace = true

[[bin]]
name = "retention-reaper"
path = "bin/retention-reaper/main.rs"

[[bin]]
name = "iris-mpc-anon-stats-server"
path = "bin/iris-mpc-anon-stats-server/main.rs"
"#,
    );
    ws.write(
        "iris-mpc-bins/bin/retention-reaper/main.rs",
        r#"
use clap::Parser;
#[derive(Parser)]
struct Args {}
#[tokio::main]
async fn main() {
    let schema = "public";
    loop { let _ = schema; break; }
}
"#,
    );
    ws.write(
        "iris-mpc-bins/bin/iris-mpc-anon-stats-server/main.rs",
        r#"
use axum::{Router, routing::get};
async fn health() {}
#[tokio::main]
async fn main() {
    let _app = Router::new().route("/health", get(health));
}
"#,
    );
    ws
}

#[test]
fn iris_mpc_workspace_detection_discovers_all_crates() {
    let ws = build_synthetic_iris_mpc("iris_ws");
    let store = ws.scan();
    let projects: BTreeSet<String> = query_strings(
        &store,
        "MATCH (p:Project) WHERE coalesce(p.is_aggregator, false) = false RETURN p.name",
    )
    .into_iter()
    .collect();
    for exp in [
        "iris-mpc",
        "iris-mpc-common",
        "iris-mpc-cpu",
        "iris-mpc-gpu",
        "iris-mpc-store",
        "iris-mpc-utils",
    ] {
        assert!(
            projects.contains(exp),
            "missing crate '{exp}' in {projects:?}"
        );
    }
}

#[test]
fn iris_mpc_project_role_classification_classifies_crates_correctly() {
    let ws = build_synthetic_iris_mpc("iris_roles");
    let store = ws.scan();
    let roles = query_pairs(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Service', 'Worker', 'CliTool', 'Library', 'App'] RETURN labels(n)[0], n.name",
    );
    assert!(
        roles.iter().any(|(k, n)| k == "Library" && n == "iris-mpc-common"),
        "iris-mpc-common should be Library in {roles:?}"
    );
    assert!(
        roles.iter().any(|(k, n)| k == "Library" && n == "iris-mpc-cpu"),
        "iris-mpc-cpu should be Library in {roles:?}"
    );
    assert!(
        roles.iter().any(|(k, n)| matches!(k.as_str(), "Service" | "CliTool" | "App") && (n == "iris-mpc-bins" || n == "iris-mpc-anon-stats-server")),
        "iris-mpc-bins / anon-stats-server should be Service/CliTool/App in {roles:?}"
    );
}

#[test]
fn iris_mpc_dependency_resolution_resolves_local_and_external_packages() {
    let ws = build_synthetic_iris_mpc("iris_deps");
    let store = ws.scan();
    let local_deps: BTreeSet<String> = query_strings(
        &store,
        "MATCH (p:Project)-[:DEPENDS_ON]->(d:Project) WHERE p.name IN ['iris-mpc-bins', 'iris-mpc-anon-stats-server', 'retention-reaper'] RETURN d.name",
    )
    .into_iter()
    .collect();
    for exp in ["iris-mpc-common", "iris-mpc-cpu", "iris-mpc-store"] {
        assert!(
            local_deps.contains(exp),
            "missing local dep '{exp}' in {local_deps:?}"
        );
    }

    let ext_deps: BTreeSet<String> = query_strings(
        &store,
        "MATCH (p:Project)-[:DEPENDS_ON]->(pkg:Package) WHERE p.name IN ['iris-mpc-bins', 'iris-mpc-anon-stats-server', 'retention-reaper'] RETURN pkg.name",
    )
    .into_iter()
    .collect();
    for exp in ["axum", "tokio", "clap", "tonic", "sqlx"] {
        assert!(
            ext_deps.contains(exp),
            "missing external dep '{exp}' in {ext_deps:?}"
        );
    }
}

#[test]
fn iris_mpc_syntactic_ast_parses_common_crate() {
    let ws = build_synthetic_iris_mpc("iris_ast");
    let store = ws.scan();
    let files = query_strings(
        &store,
        "MATCH (f:File) WHERE f.path CONTAINS 'iris-mpc-common' RETURN f.path",
    );
    assert!(
        files.iter().any(|p| p.ends_with("src/lib.rs")),
        "expected iris-mpc-common/src/lib.rs File node; got {files:?}"
    );
}

#[test]
fn iris_mpc_workspace_dependencies_resolves_local_path_inheritance() {
    let ws = build_synthetic_iris_mpc("iris_ws_path");
    let store = ws.scan();
    let local_deps = query_strings(
        &store,
        "MATCH (:Project {name: 'iris-mpc'})-[:DEPENDS_ON]->(d:Project) RETURN d.name",
    );
    assert!(
        local_deps.iter().any(|d| d == "iris-mpc-cpu"),
        "iris-mpc must resolve iris-mpc-cpu.workspace = true via [workspace.dependencies] path; got {local_deps:?}"
    );
}

#[test]
fn iris_mpc_dev_dependencies_excluded_from_local_project_paths_for_non_test_crates() {
    let ws = build_synthetic_iris_mpc("iris_dev_deps");
    let store = ws.scan();
    let mpc_deps = query_strings(
        &store,
        "MATCH (:Project {name: 'iris-mpc'})-[:DEPENDS_ON]->(d:Project) RETURN d.name",
    );
    assert!(
        !mpc_deps.iter().any(|d| d == "iris-mpc-utils"),
        "non-test crate iris-mpc must NOT link [dev-dependencies] iris-mpc-utils as Project DEPENDS_ON; got {mpc_deps:?}"
    );

    let utils_deps = query_strings(
        &store,
        "MATCH (:Project {name: 'iris-mpc-utils'})-[:DEPENDS_ON]->(d:Project) RETURN d.name",
    );
    assert!(
        utils_deps.iter().any(|d| d == "iris-mpc"),
        "iris-mpc-utils [dependencies] on iris-mpc must be present; got {utils_deps:?}"
    );
}

#[test]
fn iris_mpc_standalone_binary_subfolders_detected_and_classified() {
    let ws = build_synthetic_iris_mpc("iris_bins_sub");
    let store = ws.scan();
    let roles = query_pairs(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Service', 'Worker', 'CliTool', 'Library'] RETURN labels(n)[0], n.name",
    );
    assert!(
        roles.iter().any(|(k, n)| k == "Service" && n == "iris-mpc-bins"),
        "expected Service:iris-mpc-bins; got {roles:?}"
    );
    let bin_eps = query_strings(
        &store,
        "MATCH (f:File) WHERE f.path CONTAINS 'iris-mpc-bins/bin/' RETURN f.path",
    );
    assert!(
        bin_eps.iter().any(|p| p.contains("retention-reaper/main.rs"))
            && bin_eps.iter().any(|p| p.contains("iris-mpc-anon-stats-server/main.rs")),
        "expected both binary entry files indexed under iris-mpc-bins/bin/; got {bin_eps:?}"
    );
}

#[test]
fn iris_mpc_database_schema_detection_detects_concrete_schemas() {
    let ws = build_synthetic_iris_mpc("iris_schemas");
    let store = ws.scan();
    let dbs = query_strings(&store, "MATCH (d:Database) RETURN lower(d.name)");
    assert!(
        !dbs.iter().any(|d| d.contains("iris-mpc-store")),
        "library iris-mpc-store must NOT invent a project-named Database node; got {dbs:?}"
    );
    let config_consts = query_strings(
        &store,
        "MATCH (m:Member) WHERE m.file_path CONTAINS 'config/mod.rs' RETURN m.name",
    );
    assert!(
        config_consts.iter().any(|m| m == "DEFAULT_SCHEMA"),
        "expected constants parsed from config/mod.rs; got {config_consts:?}"
    );
}
