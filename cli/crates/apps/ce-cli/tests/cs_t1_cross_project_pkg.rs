//! Port of `CrossProjectPackageDependencyTests.cs` (7 behavioral tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use ce_http_server::project_map::build_project_map_json;
use ce_http_server::routes::ServerContext;
use ce_http_server::topology::{build_base_architecture_topology, build_service_flow_json};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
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
    parsers.register_platform(&GoPlatform);
    parsers.register_platform(&JsPlatform);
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
            "ce2_t1_cppkg_{tag}_{}_{}",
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

    fn ctx(&self) -> ServerContext {
        ServerContext {
            workspace_root: self.root.clone(),
            db_path: Some(self.db.clone()),
            version: "test".to_owned(),
            parsers: Arc::new(ParserRegistry::new()),
        }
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

fn i64_cell(val: &serde_json::Value) -> i64 {
    val.as_i64().unwrap_or(0)
}

#[test]
fn test_cross_project_go_modules_are_linked_and_have_project_type() {
    let ws = TempWorkspace::new("go_modules");
    ws.write("service-a/go.mod", "module example.com/service-a\n\ngo 1.22\n");
    ws.write("service-a/main.go", "package main\n\nfunc main() {}\n");

    ws.write(
        "service-b/go.mod",
        "module example.com/service-b\n\ngo 1.22\n\nrequire (\n    example.com/service-a v1.0.0\n)\n",
    );
    ws.write("service-b/main.go", "package main\n\nfunc main() {}\n");

    let store = ws.scan();
    let empty = BTreeMap::new();
    let cnt = i64_cell(
        &store
            .execute_cypher(
                "MATCH (p1:Project {name: 'service-b'})-[r:DEPENDS_ON]->(p2:Project {name: 'service-a'}) RETURN count(r) AS cnt",
                &empty,
            )
            .expect("query DEPENDS_ON")
            .rows[0][0],
    );
    assert_eq!(cnt, 1, "service-b should depend on service-a via workspace module resolution");

    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let node_b = arch
        .nodes
        .iter()
        .find(|n| n.name == "service-b" || n.name == "b")
        .expect("service-b in arch");
    let node_a = arch
        .nodes
        .iter()
        .find(|n| n.name == "service-a" || n.name == "a")
        .expect("service-a in arch");
    assert_eq!(node_b.props.get("project_type").map(String::as_str), Some("go"));
    assert_eq!(node_a.props.get("project_type").map(String::as_str), Some("go"));
    assert!(
        arch.edges
            .iter()
            .any(|e| e.source == node_b.id && e.target == node_a.id),
        "Architecture view should contain edge from service-b to service-a"
    );

    let hood = build_service_flow_json(&ws.ctx(), Some("service-b"))
        .expect("build_service_flow_json");
    let hood_nodes = hood["nodes"].as_array().expect("hood nodes");
    assert!(
        hood_nodes
            .iter()
            .any(|n| n["name"] == "service-a" || n["name"] == "a"),
        "service-a should appear in ServiceFlow neighborhood of service-b"
    );
    let center = hood_nodes
        .iter()
        .find(|n| n["name"] == "service-b" || n["name"] == "b")
        .expect("center node");
    assert_eq!(center["properties"]["project_type"], "go");
}

#[test]
fn test_cross_project_typescript_npm_private_and_scoped_are_linked() {
    let ws = TempWorkspace::new("ts_npm_scoped");
    ws.write(
        "common-lib/package.json",
        r#"{"name": "@myorg/common-lib", "version": "1.2.0", "private": true}"#,
    );
    ws.write("common-lib/index.ts", "export const foo = 42;\n");

    ws.write(
        "web-app/package.json",
        r#"{"name": "web-app", "version": "0.1.0", "dependencies": {"@myorg/common-lib": "workspace:*"}}"#,
    );
    ws.write(
        "web-app/main.ts",
        "import { foo } from '@myorg/common-lib';\nconsole.log(foo);\n",
    );

    let store = ws.scan();
    let empty = BTreeMap::new();
    let cnt = i64_cell(
        &store
            .execute_cypher(
                "MATCH (p1:Project {name: 'web-app'})-[r:DEPENDS_ON]->(p2:Project {name: 'common-lib'}) RETURN count(r) AS cnt",
                &empty,
            )
            .expect("query web-app -> common-lib")
            .rows[0][0],
    );
    assert_eq!(cnt, 1, "web-app should depend on common-lib via @myorg/common-lib");

    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");
    let node_app = arch.nodes.iter().find(|n| n.name == "web-app").expect("web-app");
    let node_lib = arch.nodes.iter().find(|n| n.name == "common-lib").expect("common-lib");
    assert_eq!(node_app.props.get("project_type").map(String::as_str), Some("typescript"));
    assert_eq!(node_lib.props.get("project_type").map(String::as_str), Some("typescript"));

    let edge = arch
        .edges
        .iter()
        .find(|e| e.source == node_app.id && e.target == node_lib.id)
        .expect("edge web-app -> common-lib");
    assert_eq!(edge.category, "library");
    assert_eq!(edge.props.get("dependency_type").map(String::as_str), Some("library"));
}

#[test]
fn test_dependency_type_classification_differentiates_service_call_and_library() {
    let ws = TempWorkspace::new("dep_type_class");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let db_k = NodeKind::Database.id();
        let dep_k = RelationshipKind::DependsOn.id();
        let uses_db_k = RelationshipKind::UsesDb.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'proj:client', {proj_k}, 'ClientSvc', '/src/client', '/src/client', jsonb('{{\"project_type\":\"csharp\",\"role\":\"Service\",\"is_library\":\"false\"}}')),
                  (2, 'proj:server', {proj_k}, 'ServerSvc', '/src/server', '/src/server', jsonb('{{\"project_type\":\"csharp\",\"role\":\"Service\",\"is_library\":\"false\"}}')),
                  (3, 'proj:common', {proj_k}, 'CommonLib', '/src/common', '/src/common', jsonb('{{\"project_type\":\"library\",\"role\":\"Library\",\"is_library\":\"true\"}}')),
                  (4, 'db:main', {db_k}, 'AppDb', '', '', jsonb('{{\"db_type\":\"PostgreSQL\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                  (1, 2, {dep_k}, jsonb('{{\"dependency_type\":\"service_call\"}}')),
                  (1, 3, {dep_k}, jsonb('{{\"dependency_type\":\"library\"}}')),
                  (1, 4, {uses_db_k}, jsonb('{{}}'));"
            ))
            .expect("seed dep types");
    }

    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("build_base_architecture_topology");

    let svc = arch.edges.iter().find(|e| e.source == "proj:client" && e.target == "proj:server").expect("svc edge");
    assert_eq!(svc.kind, "SERVICE_CALL");
    assert_eq!(svc.props.get("dependency_type").map(String::as_str), Some("service_call"));

    let lib = arch.edges.iter().find(|e| e.source == "proj:client" && e.target == "proj:common").expect("lib edge");
    assert_eq!(lib.kind, "LIBRARY");
    assert_eq!(lib.props.get("dependency_type").map(String::as_str), Some("library"));

    let db = arch.edges.iter().find(|e| e.source == "proj:client" && e.target == "db:main").expect("db edge");
    assert_eq!(db.kind, "USES_DB");
    assert_eq!(db.props.get("dependency_type").map(String::as_str), Some("database"));

    let hood = build_service_flow_json(&ws.ctx(), Some("proj:client")).expect("service flow");
    let hood_edges = hood["edges"].as_array().expect("hood edges");
    assert!(hood_edges.iter().any(|e| e["source"] == "proj:client" && e["target"] == "proj:server" && e["kind"] == "SERVICE_CALL" && e["properties"]["dependency_type"] == "service_call"));
    assert!(hood_edges.iter().any(|e| e["source"] == "proj:client" && e["target"] == "proj:common" && e["kind"] == "LIBRARY" && e["properties"]["dependency_type"] == "library"));
    assert!(hood_edges.iter().any(|e| e["source"] == "proj:client" && e["target"] == "db:main" && e["kind"] == "USES_DB" && e["properties"]["dependency_type"] == "database"));
}

#[test]
fn test_dotnet_project_reference_dependency_type_detected_as_library() {
    let ws = TempWorkspace::new("dotnet_ref_lib");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let dep_k = RelationshipKind::DependsOn.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'workspace:project:Acme.Imaging.API:', {proj_k}, 'Acme.Imaging.API', 'Acme.Imaging.API', 'Acme.Imaging.API', jsonb('{{\"project_type\":\"csharp\",\"framework\":\"ASP.NET Core\"}}')),
                  (2, 'workspace:project:Acme.Imaging.Core:', {proj_k}, 'Acme.Imaging.Core', 'Acme.Imaging.Core', 'Acme.Imaging.Core', jsonb('{{\"project_type\":\"csharp\",\"framework\":\"ASP.NET Core\"}}')),
                  (3, 'workspace:project:Acme.Imaging.Models:', {proj_k}, 'Acme.Imaging.Models', 'Acme.Imaging.Models', 'Acme.Imaging.Models', jsonb('{{\"project_type\":\"csharp\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                  (1, 2, {dep_k}, jsonb('{{}}')),
                  (1, 3, {dep_k}, jsonb('{{}}'));"
            ))
            .expect("seed dotnet refs");
    }

    let hood = build_service_flow_json(&ws.ctx(), Some("workspace:project:Acme.Imaging.API:"))
        .expect("service flow");
    let hood_edges = hood["edges"].as_array().expect("hood edges");

    let core_edge = hood_edges
        .iter()
        .find(|e| e["target"] == "workspace:project:Acme.Imaging.Core:")
        .expect("edge to Acme.Imaging.Core");
    assert_eq!(core_edge["kind"], "LIBRARY");
    assert_eq!(core_edge["properties"]["dependency_type"], "library");

    let models_edge = hood_edges
        .iter()
        .find(|e| e["target"] == "workspace:project:Acme.Imaging.Models:")
        .expect("edge to Acme.Imaging.Models");
    assert_eq!(models_edge["kind"], "LIBRARY");
    assert_eq!(models_edge["properties"]["dependency_type"], "library");
}

#[test]
fn test_external_packages_are_surfaced_in_neighborhood_and_arch_graph() {
    let ws = TempWorkspace::new("ext_pkgs");
    {
        let store = GraphStore::open(&ws.db).expect("open writable store");
        let proj_k = NodeKind::Project.id();
        let pkg_k = NodeKind::Package.id();
        let dep_k = RelationshipKind::DependsOn.id();
        store
            .seed_test_sql(&format!(
                "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
                  (1, 'workspace:project:Admin:', {proj_k}, 'esports-admin-application', 'Admin', 'Admin', jsonb('{{\"project_type\":\"typescript\",\"role\":\"App\"}}')),
                  (2, 'workspace:package:@angular/core', {pkg_k}, '@angular/core', '', '', jsonb('{{\"version\":\"^13.0.1\",\"type\":\"npm\"}}')),
                  (3, 'workspace:package:rxjs', {pkg_k}, 'rxjs', '', '', jsonb('{{\"version\":\"^7.5.5\",\"type\":\"npm\"}}'));
                 INSERT INTO edges (from_id, to_id, kind, properties) VALUES
                  (1, 2, {dep_k}, jsonb('{{}}')),
                  (1, 3, {dep_k}, jsonb('{{}}'));"
            ))
            .expect("seed ext pkgs");
    }

    let hood = build_service_flow_json(&ws.ctx(), Some("esports-admin-application"))
        .expect("service flow");
    let hood_nodes = hood["nodes"].as_array().expect("hood nodes");
    let hood_edges = hood["edges"].as_array().expect("hood edges");
    assert_eq!(hood_nodes.len(), 3, "Should have center project + 2 packages");

    let angular = hood_nodes
        .iter()
        .find(|n| n["id"] == "workspace:package:@angular/core")
        .expect("@angular/core in hood");
    assert_eq!(angular["kind"], "Package");
    assert_eq!(angular["displayName"], "@angular/core@^13.0.1");
    assert_eq!(angular["properties"]["column"], "right");
    assert_eq!(angular["properties"]["is_library"], "true");
    assert_eq!(angular["properties"]["package_type"], "npm");

    let angular_edge = hood_edges
        .iter()
        .find(|e| e["target"] == "workspace:package:@angular/core")
        .expect("edge to @angular/core");
    assert_eq!(angular_edge["kind"], "LIBRARY");
    assert_eq!(angular_edge["category"], "library");

    let center = hood_nodes
        .iter()
        .find(|n| n["id"] == "workspace:project:Admin:")
        .expect("center project");
    assert_eq!(center["properties"]["package_count"], "2");

    let store = GraphStore::open_read_only(&ws.db).expect("open read-only");
    let arch = build_base_architecture_topology(&store, &ws.root, true, true, false)
        .expect("arch graph");
    let arch_proj = arch
        .nodes
        .iter()
        .find(|n| n.id == "workspace:project:Admin:")
        .expect("arch proj");
    assert_eq!(arch_proj.props.get("package_count").map(String::as_str), Some("2"));
    assert!(arch.nodes.iter().any(|n| n.kind == "Package"));
    assert!(arch.edges.iter().any(|e| e.target == "workspace:package:@angular/core" && e.kind == "LIBRARY"));
}

#[test]
fn test_sub_projects_absorbed_workers_site_and_shared_file_contains() {
    let ws = TempWorkspace::new("cfworker_subproj");
    ws.write(
        "src/services/cf-worker/package.json",
        r#"{"name": "atscfworkers", "devDependencies": {"gulp": "^4.0.0", "webpack": "^5.0.0"}}"#,
    );
    ws.write(
        "src/services/cf-worker/gulpfile.js",
        "const gulp = require('gulp');",
    );

    ws.write(
        "src/services/cf-worker/workers/tracker-worker/wrangler.toml",
        "name = \"tracker-worker-dev\"\nmain = \"workers-site/index.js\"\n[site]\nbucket = \"./public\"\n",
    );
    ws.write(
        "src/services/cf-worker/workers/tracker-worker/workers-site/package.json",
        r#"{"name": "workers-site"}"#,
    );
    ws.write(
        "src/services/cf-worker/workers/tracker-worker/workers-site/index.js",
        "import { saveImpression } from './src/save-impression';\nexport function handleTrack() { return saveImpression(); }\n",
    );
    ws.write(
        "src/services/cf-worker/workers/tracker-worker/workers-site/src/save-impression.js",
        "export function saveImpression() { return true; }\n",
    );
    ws.write(
        "src/services/cf-worker/workers/tracker-worker/public_src/land_backends/1110/landing.js",
        "console.log('static landing');",
    );

    ws.write(
        "src/services/cf-worker/workers/queue-consumer-worker/wrangler.toml",
        "name = \"queue-consumer-worker\"\nmain = \"workers-site/index.js\"\n",
    );
    ws.write(
        "src/services/cf-worker/workers/queue-consumer-worker/workers-site/index.js",
        "import { saveImpression } from '../../tracker-worker/workers-site/src/save-impression';\nexport function handleQueue() { return saveImpression(); }\n",
    );

    let store = ws.scan();
    let empty = BTreeMap::new();
    let proj_names: Vec<String> = store
        .execute_cypher("MATCH (p:Project) RETURN p.name", &empty)
        .expect("query projects")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(proj_names.iter().any(|n| n == "cf-worker"), "got: {proj_names:?}");
    assert!(proj_names.iter().any(|n| n == "tracker-worker-dev"), "got: {proj_names:?}");
    assert!(proj_names.iter().any(|n| n == "queue-consumer-worker"), "got: {proj_names:?}");
    assert!(!proj_names.iter().any(|n| n == "workers-site"), "workers-site must be absorbed, got: {proj_names:?}");

    let sub_projs: Vec<String> = store
        .execute_cypher(
            "MATCH (p:Project {name: 'cf-worker'})-[:CONTAINS]->(sub:Project) RETURN sub.name",
            &empty,
        )
        .expect("query subprojects")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        sub_projs.iter().any(|n| n == "tracker-worker-dev")
            && sub_projs.iter().any(|n| n == "queue-consumer-worker"),
        "cf-worker should contain tracker-worker-dev and queue-consumer-worker, got: {sub_projs:?}"
    );

    let owner_projs: Vec<String> = store
        .execute_cypher(
            "MATCH (p:Project)-[:CONTAINS]->(f:File) WHERE f.path CONTAINS 'save-impression.js' RETURN p.name",
            &empty,
        )
        .expect("query file owners")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(
        owner_projs.iter().any(|n| n == "tracker-worker-dev")
            && owner_projs.iter().any(|n| n == "queue-consumer-worker"),
        "save-impression.js should be contained in both tracker-worker-dev and queue-consumer-worker, got: {owner_projs:?}"
    );

    let pm = build_project_map_json(&ws.ctx(), Some("cf-worker")).expect("project map");
    let pm_names: Vec<String> = pm["nodes"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|n| n["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    assert!(
        pm_names.iter().any(|n| n == "tracker-worker-dev")
            && pm_names.iter().any(|n| n == "queue-consumer-worker"),
        "ProjectMap of cf-worker should list tracker-worker-dev and queue-consumer-worker, got: {pm_names:?}"
    );
}

#[test]
fn test_nx_single_package_json_discovers_projects_and_resolves_dependencies() {
    let ws = TempWorkspace::new("nx_single_pkg");
    ws.write(
        "package.json",
        r#"{"name": "@org/source", "version": "1.0.0", "private": true, "dependencies": {"react": "^19.0.0"}, "devDependencies": {"storybook": "^8.0.0"}}"#,
    );
    ws.write("nx.json", r#"{"defaultBase": "main"}"#);
    ws.write(
        "tsconfig.base.json",
        r#"{"compilerOptions": {"paths": {"@org/shared": ["libs/shared/src/index.ts"], "@org/shared/*": ["libs/shared/src/*"]}}}"#,
    );

    ws.write(
        "apps/web-app/project.json",
        r#"{"name": "web-app", "projectType": "application", "sourceRoot": "apps/web-app/src"}"#,
    );
    ws.write(
        "apps/web-app/src/index.ts",
        "import { helper } from '@org/shared';\nexport function run() { return helper(); }\n",
    );

    ws.write(
        "libs/shared/project.json",
        r#"{"name": "shared", "projectType": "library", "sourceRoot": "libs/shared/src"}"#,
    );
    ws.write(
        "libs/shared/src/index.ts",
        "export function helper() { return 42; }\n",
    );

    ws.write(
        "apps/storybook/project.json",
        r#"{"name": "storybook", "projectType": "application", "sourceRoot": "apps/storybook/src"}"#,
    );
    ws.write(
        "apps/storybook/src/index.ts",
        "export function preview() { return 'preview'; }\n",
    );

    let store = ws.scan();
    let empty = BTreeMap::new();
    let proj_names: Vec<String> = store
        .execute_cypher("MATCH (p:Project) RETURN p.name", &empty)
        .expect("query projects")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(proj_names.iter().any(|n| n == "web-app"), "got: {proj_names:?}");
    assert!(proj_names.iter().any(|n| n == "shared"), "got: {proj_names:?}");
    assert!(proj_names.iter().any(|n| n == "storybook"), "got: {proj_names:?}");

    let children: Vec<String> = store
        .execute_cypher(
            "MATCH (root:Project)-[:CONTAINS]->(child:Project) RETURN child.name",
            &empty,
        )
        .expect("query contains")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect();
    assert!(children.iter().any(|n| n == "web-app"), "got: {children:?}");
    assert!(children.iter().any(|n| n == "shared"), "got: {children:?}");
    assert!(children.iter().any(|n| n == "storybook"), "got: {children:?}");

    let dep_cnt = i64_cell(
        &store
            .execute_cypher(
                "MATCH (app:Project {name: 'web-app'})-[r:DEPENDS_ON]->(lib:Project {name: 'shared'}) RETURN count(r) AS cnt",
                &empty,
            )
            .expect("query web-app -> shared")
            .rows[0][0],
    );
    assert!(dep_cnt > 0, "web-app must depend on shared");

    let sb_cnt = i64_cell(
        &store
            .execute_cypher(
                "MATCH (p:Project)-[r:DEPENDS_ON]->(s:Project {name: 'storybook'}) RETURN count(r) AS cnt",
                &empty,
            )
            .expect("query -> storybook")
            .rows[0][0],
    );
    assert_eq!(sb_cnt, 0, "devDependency 'storybook' must NOT be linked as project-to-project DEPENDS_ON");
}
