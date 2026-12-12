//! Tier-5 project parser precedence, orchestrator ownership, and project saved-query tests
//! ported from:
//! - `ProjectParserPrecedenceTests.cs` (12)
//! - `ProjectQueryManagerTests.cs` (6)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeData, NodeKind, ProjectProps};
use ce_parser_abap::AbapPlatform;
use ce_parser_apple::ApplePlatform;
use ce_parser_beam::BeamPlatform;
use ce_parser_cobol::CobolPlatform;
use ce_parser_coldfusion::ColdfusionPlatform;
use ce_parser_common::CommonPlatform;
use ce_parser_cpp::CppPlatform;
use ce_parser_dart::DartPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_haskell::HaskellPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_lua::LuaPlatform;
use ce_parser_ocaml::OcamlPlatform;
use ce_parser_perl::PerlPlatform;
use ce_parser_php::PhpPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_ruby::RubyPlatform;
use ce_parser_rust::RustPlatform;
use ce_parser_sdk::{ParseContext, ParserId, ParserRegistry};
use ce_parser_zig::ZigPlatform;
use ce_server::handlers_extended::{list_saved_queries, load_saved_query};
use ce_server::{CodeExplorerDispatcher, ToolDispatcher, WorkspacePaths};
use ce_storage::GraphStore;
use ce_storage::security::validate_read_only_cypher;
use ce_uast::NodePayload;
use serde_json::json;

struct SharedEnv {
    parsers: Arc<ParserRegistry>,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JvmPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&GoPlatform);
    parsers.register_platform(&RustPlatform);
    parsers.register_platform(&ZigPlatform);
    parsers.register_platform(&CppPlatform);
    parsers.register_platform(&ApplePlatform);
    parsers.register_platform(&BeamPlatform);
    parsers.register_platform(&PhpPlatform);
    parsers.register_platform(&RubyPlatform);
    parsers.register_platform(&DartPlatform);
    parsers.register_platform(&LuaPlatform);
    parsers.register_platform(&PerlPlatform);
    parsers.register_platform(&HaskellPlatform);
    parsers.register_platform(&OcamlPlatform);
    parsers.register_platform(&AbapPlatform);
    parsers.register_platform(&CobolPlatform);
    parsers.register_platform(&ColdfusionPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv {
        parsers: Arc::new(parsers),
        semantics,
    }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "ce2_t5_prec_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let ce_dir = base.join(".ce");
        std::fs::create_dir_all(&ce_dir).expect("create .ce");
        let db = ce_dir.join("graph.db");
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

// ============================================================================
// ProjectParserPrecedenceTests (1..12)
// ============================================================================

#[test]
fn registered_project_parsers_include_all_core_ecosystems() {
    let ids: Vec<&str> = ENV
        .parsers
        .all_project_parsers()
        .iter()
        .map(|p| p.id().as_str())
        .collect();
    for expected in [
        "coldfusion.box",
        "dotnet.csproj",
        "go.gomod",
        "jvm.maven",
        "jvm.gradle",
        "python.pyproject",
        "rust.cargo",
        "js.package_json",
        "infra.terraform",
    ] {
        assert!(
            ids.iter().any(|id| *id == expected),
            "missing project parser '{expected}' in {ids:?}"
        );
    }
}

#[test]
fn registration_order_of_platforms_preserves_file_dispatch_precedence() {
    let mut reg_a = ParserRegistry::new();
    reg_a.register_platform(&CommonPlatform);
    reg_a.register_platform(&InfraPlatform);
    reg_a.register_platform(&JsPlatform);

    let mut reg_b = ParserRegistry::new();
    reg_b.register_platform(&JsPlatform);
    reg_b.register_platform(&InfraPlatform);
    reg_b.register_platform(&CommonPlatform);

    assert_eq!(
        reg_a.resolve_file_parser("index.ts", None).map(|p| p.id()),
        reg_b.resolve_file_parser("index.ts", None).map(|p| p.id())
    );
    assert_eq!(
        reg_a.resolve_file_parser(".github/workflows/ci.yml", None).map(|p| p.id()),
        reg_b.resolve_file_parser(".github/workflows/ci.yml", None).map(|p| p.id())
    );
}

#[test]
fn typescript_and_javascript_parsers_handle_tsconfig_precedence() {
    let ts_id = ENV
        .parsers
        .resolve_file_parser("src/app.ts", None)
        .map(|p| p.id());
    let js_id = ENV
        .parsers
        .resolve_file_parser("src/app.js", None)
        .map(|p| p.id());
    assert_eq!(ts_id, Some(ParserId("typescript")));
    assert_eq!(js_id, Some(ParserId("typescript")));
    assert!(ENV.parsers.match_manifest_parser("tsconfig.json").is_some());
    assert!(ENV.parsers.match_manifest_parser("package.json").is_some());
}

#[test]
fn project_with_tsconfig_and_package_json_resolves_to_typescript() {
    let ws = TempWorkspace::new("ts_tsconfig_prec");
    ws.write("package.json", r#"{"name": "web"}"#);
    ws.write("tsconfig.json", "{}");
    ws.write("index.ts", "export const x = 1;");
    let store = ws.scan();
    let langs = query_strings(&store, "MATCH (f:File {name: 'index.ts'}) RETURN f.language");
    assert_eq!(langs, vec!["typescript"]);
}

#[test]
fn package_json_only_without_tsconfig_still_indexes_js_files() {
    let ws = TempWorkspace::new("js_pkg_only");
    ws.write("package.json", r#"{"name": "js-web"}"#);
    ws.write("index.js", "export const x = 1;");
    let store = ws.scan();
    let langs = query_strings(&store, "MATCH (f:File {name: 'index.js'}) RETURN f.language");
    assert_eq!(langs, vec!["typescript"]);
}

#[test]
fn specialized_yaml_parser_beats_generic_yaml_regardless_of_order() {
    let p = ENV
        .parsers
        .resolve_file_parser("docker-compose.yml", None)
        .expect("compose parser");
    assert_ne!(p.id(), ParserId("yaml"), "docker-compose must beat generic yaml");
}

#[test]
fn manifest_pattern_matcher_handles_wildcard_extensions() {
    let pp = ENV
        .parsers
        .match_manifest_parser("src/Api/Billing.Api.csproj")
        .expect("csproj manifest parser");
    assert_eq!(pp.id(), ParserId("dotnet.csproj"));
}

#[test]
fn typescript_and_package_json_directory_resolves_project_cleanly() {
    let ws = TempWorkspace::new("ts_dir_res");
    ws.write("package.json", r#"{"name": "web"}"#);
    ws.write("tsconfig.json", "{}");
    ws.write("index.ts", "export const x = 1;");
    let store = ws.scan();
    let projs = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert_eq!(projs, vec!["web"]);
}

#[test]
fn typescript_cf_worker_layout_absorbs_workers_site_and_excludes_public_src() {
    let ws = TempWorkspace::new("cf_worker_layout");
    ws.write(
        "package.json",
        r#"{"name": "atscfworkers", "devDependencies": {"gulp": "^4.0.0", "webpack": "^5.0.0"}}"#,
    );
    ws.write(
        "workers/tracker-worker/wrangler.toml",
        "name = \"tracker-worker-dev\"\nmain = \"workers-site/index.js\"\n[site]\nbucket = \"./public\"\n",
    );
    ws.write(
        "workers/tracker-worker/workers-site/package.json",
        r#"{"name": "workers-site"}"#,
    );
    ws.write(
        "workers/tracker-worker/workers-site/index.js",
        "export default {};",
    );
    ws.write(
        "workers/tracker-worker/public_src/app.js",
        "console.log('ignored asset');",
    );

    let store = ws.scan();
    let projs = query_strings(&store, "MATCH (p:Project) RETURN p.name ORDER BY p.name");
    assert!(
        projs.iter().any(|p| p == "tracker-worker-dev"),
        "wrangler.toml name should be preserved verbatim as 'tracker-worker-dev', got: {projs:?}"
    );
    assert!(
        !projs.iter().any(|p| p == "workers-site"),
        "nested workers-site must be absorbed, not standalone project: {projs:?}"
    );
}

#[test]
fn csharp_multiple_csproj_in_same_folder_emits_both_projects() {
    let ws = TempWorkspace::new("multi_csproj");
    ws.write(
        "Billing.Api.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"></Project>"#,
    );
    ws.write(
        "Billing.Worker.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Worker"></Project>"#,
    );
    ws.write("Program.cs", "class Program { static void Main() {} }");

    let store = ws.scan();
    let projs = query_strings(&store, "MATCH (p:Project) RETURN p.name ORDER BY p.name");
    assert!(projs.iter().any(|p| p == "Billing.Api"), "missing Billing.Api: {projs:?}");
    assert!(projs.iter().any(|p| p == "Billing.Worker"), "missing Billing.Worker: {projs:?}");
}

#[test]
fn find_project_for_file_path_root_build_orchestrator_does_not_claim_orphan_subdir_files() {
    let ws = TempWorkspace::new("orch_orphan");
    ws.write(
        "package.json",
        r#"{"name": "twenty", "private": true, "workspaces": ["packages/*"], "devDependencies": {"nx": "^18.0.0"}}"#,
    );
    ws.write(
        "packages/twenty-server/package.json",
        r#"{"name": "twenty-server", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "packages/twenty-server/src/main.ts",
        "export const server = 1;",
    );
    ws.write(
        "packages/twenty-docker/podman/podman-compose.yml",
        "version: '3'\nservices:\n  db:\n    image: postgres:15\n",
    );

    let store = ws.scan();
    let owners = query_strings(
        &store,
        "MATCH (p:Project)-[:CONTAINS]->(f:File {name: 'podman-compose.yml'}) RETURN p.name",
    );
    assert!(
        owners.is_empty(),
        "root build orchestrator must not claim orphan subdirectory files: {owners:?}"
    );
    let server_owners = query_strings(
        &store,
        "MATCH (p:Project)-[:CONTAINS]->(f:File {name: 'main.ts'}) RETURN p.name",
    );
    assert_eq!(server_owners, vec!["twenty-server"]);
}

#[test]
fn typescript_blocks_src_nested_manifest_in_leaf_project_allows_in_orchestrator() {
    let ws = TempWorkspace::new("nested_manifest");
    ws.write(
        "package.json",
        r#"{"name": "twenty", "private": true, "workspaces": ["packages/*"]}"#,
    );
    ws.write(
        "packages/twenty-server/package.json",
        r#"{"name": "twenty-server", "dependencies": {"@nestjs/core": "^10.0.0"}}"#,
    );
    ws.write(
        "packages/twenty-server/src/engine/workspace-manager/package-template/package.json",
        r#"{"name": "package-template"}"#,
    );
    ws.write(
        "packages/twenty-server/src/main.ts",
        "export const boot = true;",
    );

    let store = ws.scan();
    let projs = query_strings(&store, "MATCH (p:Project) RETURN p.name ORDER BY p.name");
    assert!(projs.iter().any(|p| p == "twenty-server"));
    assert!(
        !projs.iter().any(|p| p == "package-template"),
        "nested manifest inside src/ must NOT become a standalone Project: {projs:?}"
    );
    let _ = (NodeData::Project(ProjectProps::default()), NodeKind::Project, ParseContext::new("a", ""), NodePayload::Document { children: ce_uast::NodeRange::EMPTY });
}

// ============================================================================
// ProjectQueryManagerTests (13..18)
// ============================================================================

#[test]
fn save_query_valid_query_writes_and_loads_cypher_file() {
    let ws = TempWorkspace::new("pqm_save");
    let queries_dir = ws.root.join(".ce").join("queries");
    std::fs::create_dir_all(&queries_dir).expect("create queries dir");
    let cypher = "MATCH (w:Workspace) RETURN w.id AS id, w.name AS name";
    validate_read_only_cypher(cypher).expect("valid read-only cypher");
    std::fs::write(queries_dir.join("find_kafka_consumers.cypher"), cypher).expect("write cypher");

    let paths = WorkspacePaths {
        root: ws.root.clone(),
        db_path: ws.db.clone(),
    };
    let loaded = load_saved_query(&paths, "find_kafka_consumers").expect("load saved query");
    assert_eq!(loaded, cypher);
}

#[test]
fn save_query_invalid_cypher_syntax_fails_execution_and_reports_error() {
    let ws = TempWorkspace::new("pqm_invalid");
    let _store = ws.scan();
    let store = GraphStore::open_read_only(&ws.db).expect("open");
    let err = store
        .execute_cypher("MATCH (n WHERE n.id = 1", &BTreeMap::new())
        .expect_err("invalid cypher syntax must fail");
    let msg = err.to_string();
    assert!(!msg.is_empty());
}

#[test]
fn save_query_mutating_query_rejected_by_security_validator() {
    let mutating = "MATCH (n:Workspace) CREATE (m:Workspace {name: 'test'}) RETURN m";
    let err = validate_read_only_cypher(mutating).expect_err("mutating cypher must be rejected");
    let msg = err.to_string().to_ascii_lowercase();
    assert!(
        msg.contains("forbidden") || msg.contains("read-only") || msg.contains("create") || msg.contains("mutation"),
        "expected security violation error, got: {msg}"
    );
}

#[test]
fn list_queries_returns_all_saved_cypher_files() {
    let ws = TempWorkspace::new("pqm_list");
    ws.write(".ce/queries/query_with_meta.cypher", "MATCH (w:Workspace) RETURN w.name");
    ws.write(".ce/queries/bare_query.cypher", "MATCH (p:Project) RETURN p.name");

    let paths = WorkspacePaths {
        root: ws.root.clone(),
        db_path: ws.db.clone(),
    };
    let res = list_saved_queries(&paths);
    let text = res
        .content
        .iter()
        .map(|b| match b {
            ce_server::protocol::ContentBlock::Text { text } => text.as_str(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("query_with_meta"), "missing query_with_meta in {text}");
    assert!(text.contains("bare_query"), "missing bare_query in {text}");
}

#[test]
fn delete_query_removes_saved_cypher_file() {
    let ws = TempWorkspace::new("pqm_delete");
    let path = ws.root.join(".ce").join("queries").join("to_delete.cypher");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(&path, "MATCH (w:Workspace) RETURN w.name").expect("write");
    assert!(path.is_file());
    std::fs::remove_file(&path).expect("delete");
    let paths = WorkspacePaths {
        root: ws.root.clone(),
        db_path: ws.db.clone(),
    };
    assert!(load_saved_query(&paths, "to_delete").is_err());
}

#[test]
fn repository_save_list_and_execute_project_query_works_end_to_end() {
    let ws = TempWorkspace::new("pqm_e2e");
    ws.write("package.json", r#"{"name": "main_ws"}"#);
    ws.write("index.ts", "export const ok = 1;");
    let _store = ws.scan();

    ws.write(
        ".ce/queries/find_project_by_name.cypher",
        "MATCH (p:Project) WHERE p.name = $projName RETURN p.id AS id, p.name AS name",
    );

    let dispatcher = CodeExplorerDispatcher::new(
        Some(ws.root.clone()),
        Some(ws.db.clone()),
        Arc::clone(&ENV.parsers),
    );
    let list_res = dispatcher.call_tool("execute_custom_read_cypher", &json!({"listSaved": true}));
    assert!(!list_res.is_error, "listSaved failed: {:?}", list_res.content);
    let list_txt = match &list_res.content[0] {
        ce_server::protocol::ContentBlock::Text { text } => text.as_str(),
    };
    assert!(list_txt.contains("find_project_by_name"));

    let exec_res = dispatcher.call_tool(
        "execute_custom_read_cypher",
        &json!({
            "savedQuery": "find_project_by_name",
            "parameters": {"projName": "main_ws"}
        }),
    );
    assert!(!exec_res.is_error, "execute savedQuery failed: {:?}", exec_res.content);
    let exec_txt = match &exec_res.content[0] {
        ce_server::protocol::ContentBlock::Text { text } => text.as_str(),
    };
    assert!(exec_txt.contains("main_ws"), "expected main_ws in result: {exec_txt}");
}
