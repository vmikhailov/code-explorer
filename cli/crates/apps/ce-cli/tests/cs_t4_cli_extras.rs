//! Tier-4 CLI Extras & Regression tests ported from:
//! - `ClearWorkspacesTests.cs` (8 tests)
//! - `StatusCommandTests.cs` (2 tests)
//! - `WorkspaceDoctorTests.cs` (1 test)
//! - `GatewayTracingTests.cs` (1 test)
//! - `TestFileClassificationTests.cs` (3 tests)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::{
    CURRENT_SCHEMA_VERSION, GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord,
    StorageError,
};
use serde_json::Value;

static SEQ: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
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
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_cli_extras_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        let db = root.join(".ce").join("graph.db");
        Self { root, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn remove(&self, rel: &str) {
        let full = self.root.join(rel);
        if full.is_dir() {
            let _ = std::fs::remove_dir_all(full);
        } else {
            let _ = std::fs::remove_file(full);
        }
    }

    fn scan(&self, clear: bool) -> GraphStore {
        let env = &*ENV;
        if let Some(parent) = self.db.parent() {
            std::fs::create_dir_all(parent).expect("create .ce dir");
        }
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = clear;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open graph.db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn run_ce(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_ce"))
        .args(args)
        .output()
        .expect("execute ce binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

// =========================================================================
// ClearWorkspacesTests.cs (8 tests adapted to per-workspace .ce/graph.db & incremental scan)
// =========================================================================

#[test]
fn clear_workspace_by_dir_deletes_only_target_workspace() {
    let ws_a = TempWorkspace::new("clear_a");
    let ws_b = TempWorkspace::new("clear_b");
    ws_a.write("a.cs", "public class A {}");
    ws_b.write("b.cs", "public class B {}");
    drop(ws_a.scan(true));
    drop(ws_b.scan(true));

    assert!(ws_a.db.is_file());
    assert!(ws_b.db.is_file());

    let (code, _, err) = run_ce(&["clear", "-d", &ws_a.root.to_string_lossy()]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(!ws_a.db.exists(), "ws_a db should be deleted");
    assert!(ws_b.db.is_file(), "ws_b db should remain intact");
}

#[test]
fn clear_workspace_by_db_path_deletes_target_db() {
    let ws_a = TempWorkspace::new("clear_db_a");
    let ws_b = TempWorkspace::new("clear_db_b");
    ws_a.write("a.cs", "public class A {}");
    ws_b.write("b.cs", "public class B {}");
    drop(ws_a.scan(true));
    drop(ws_b.scan(true));

    let (code, _, err) = run_ce(&["clear", "--db", &ws_b.db.to_string_lossy()]);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(!ws_b.db.exists(), "ws_b db should be deleted");
    assert!(ws_a.db.is_file(), "ws_a db should remain intact");
}

#[test]
fn clear_workspace_when_already_cleared_reports_no_db_cleanly() {
    let ws = TempWorkspace::new("clear_missing");
    let (init_code, _, _) = run_ce(&["init", "MissingTest", "-d", &ws.root.to_string_lossy()]);
    assert_eq!(init_code, 0);

    let (c1, _, _) = run_ce(&["clear", "-d", &ws.root.to_string_lossy()]);
    assert_eq!(c1, 0);
    let (c2, out2, _) = run_ce(&["clear", "-d", &ws.root.to_string_lossy()]);
    assert_eq!(c2, 0);
    assert!(out2.contains("No graph database found"), "{out2}");
}

#[test]
fn clear_all_scan_clear_rebuilds_database_from_scratch() {
    let ws = TempWorkspace::new("clear_rebuild");
    ws.write("One.cs", "public class One {}");
    let s1 = ws.scan(true);
    let cnt1 = s1
        .execute_cypher("MATCH (t:Type {name: 'One'}) RETURN count(t)", &BTreeMap::new())
        .unwrap()
        .rows[0][0]
        .as_i64()
        .unwrap();
    assert_eq!(cnt1, 1);
    drop(s1);

    ws.remove("One.cs");
    ws.write("Two.cs", "public class Two {}");
    let s2 = ws.scan(true);
    let cnt_one = s2
        .execute_cypher("MATCH (t:Type {name: 'One'}) RETURN count(t)", &BTreeMap::new())
        .unwrap()
        .rows[0][0]
        .as_i64()
        .unwrap();
    let cnt_two = s2
        .execute_cypher("MATCH (t:Type {name: 'Two'}) RETURN count(t)", &BTreeMap::new())
        .unwrap()
        .rows[0][0]
        .as_i64()
        .unwrap();
    assert_eq!(cnt_one, 0);
    assert_eq!(cnt_two, 1);
}

#[test]
fn clear_multiple_workspaces_independently() {
    let ws1 = TempWorkspace::new("clear_multi1");
    let ws2 = TempWorkspace::new("clear_multi2");
    ws1.write("One.cs", "public class One {}");
    ws2.write("Two.cs", "public class Two {}");
    drop(ws1.scan(true));
    drop(ws2.scan(true));

    let (c1, _, _) = run_ce(&["clear", "-d", &ws1.root.to_string_lossy()]);
    assert_eq!(c1, 0);
    assert!(!ws1.db.exists());
    assert!(ws2.db.is_file());
}

#[test]
fn clear_subpath_removal_deletes_only_subpath_hierarchy_on_rescan() {
    let ws = TempWorkspace::new("clear_subpath");
    ws.write(
        "src/service-a/ServiceA.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write("src/service-a/file.cs", "public class ServiceA {}");
    ws.write(
        "src/service-b/ServiceB.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write("src/service-b/file.cs", "public class ServiceB {}");
    drop(ws.scan(true));

    ws.remove("src/service-a");
    let store = ws.scan(false);

    let a_cnt = store
        .execute_cypher(
            "MATCH (n) WHERE n.name CONTAINS 'ServiceA' RETURN count(n)",
            &BTreeMap::new(),
        )
        .unwrap()
        .rows[0][0]
        .as_i64()
        .unwrap();
    let b_cnt = store
        .execute_cypher(
            "MATCH (t:Type {name: 'ServiceB'}) RETURN count(t)",
            &BTreeMap::new(),
        )
        .unwrap()
        .rows[0][0]
        .as_i64()
        .unwrap();
    assert_eq!(a_cnt, 0, "service-a nodes must be removed");
    assert_eq!(b_cnt, 1, "service-b nodes must remain");
}

#[test]
fn clear_large_workspace_fast_wipe() {
    let ws = TempWorkspace::new("clear_fast_wipe");
    std::fs::create_dir_all(ws.db.parent().unwrap()).unwrap();

    let mut owned_ids = Vec::with_capacity(4001);
    let mut owned_names = Vec::with_capacity(4001);
    let mut owned_paths = Vec::with_capacity(4001);
    owned_ids.push("ws".to_owned());
    owned_names.push("big-workspace".to_owned());
    owned_paths.push("/big-workspace".to_owned());
    for i in 0..2000 {
        owned_ids.push(format!("ws:p:{i}"));
        owned_names.push(format!("proj{i}"));
        owned_paths.push(format!("/big-workspace/proj{i}"));
        owned_ids.push(format!("ws:f:{i}"));
        owned_names.push("file.cs".to_owned());
        owned_paths.push(format!("/big-workspace/proj{i}/file.cs"));
    }

    let mut nodes = Vec::with_capacity(4001);
    let mut edges = Vec::with_capacity(4000);
    nodes.push(IndexedNodeRecord {
        nid: 1,
        id: &owned_ids[0],
        kind: NodeKind::Workspace,
        name: &owned_names[0],
        path: Some(&owned_paths[0]),
        file_path: None,
        properties_json: "{}".to_owned(),
    });
    for i in 0..2000usize {
        let p_idx = 1 + i * 2;
        let f_idx = p_idx + 1;
        let p_nid = (p_idx + 1) as i64;
        let f_nid = (f_idx + 1) as i64;
        nodes.push(IndexedNodeRecord {
            nid: p_nid,
            id: &owned_ids[p_idx],
            kind: NodeKind::Project,
            name: &owned_names[p_idx],
            path: Some(&owned_paths[p_idx]),
            file_path: None,
            properties_json: "{}".to_owned(),
        });
        nodes.push(IndexedNodeRecord {
            nid: f_nid,
            id: &owned_ids[f_idx],
            kind: NodeKind::File,
            name: &owned_names[f_idx],
            path: Some(&owned_paths[f_idx]),
            file_path: Some(&owned_paths[f_idx]),
            properties_json: "{}".to_owned(),
        });
        edges.push(IndexedEdgeRecord {
            from_nid: 1,
            to_nid: p_nid,
            kind: RelationshipKind::Contains,
            properties_json: None,
        });
        edges.push(IndexedEdgeRecord {
            from_nid: p_nid,
            to_nid: f_nid,
            kind: RelationshipKind::Contains,
            properties_json: None,
        });
    }
    IndexedGraphWriter::write_atomic(&ws.db, &ws.root, &nodes, &edges, &[], &[], false)
        .expect("write 4k nodes");

    let started = std::time::Instant::now();
    let (code, _, err) = run_ce(&["clear", "-d", &ws.root.to_string_lossy()]);
    let elapsed_ms = started.elapsed().as_millis();
    assert_eq!(code, 0, "stderr: {err}");
    assert!(
        elapsed_ms < 2000,
        "Clear took {elapsed_ms} ms, expected < 2000 ms"
    );
    assert!(!ws.db.exists());
}

#[test]
fn clear_subpath_deletes_associated_symbols_and_calls() {
    let ws = TempWorkspace::new("clear_symbols");
    ws.write(
        "src/service-a/ServiceA.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write(
        "src/service-a/file.cs",
        r#"public class OrderService { public void Process() { Log("hi"); } void Log(string s) {} }"#,
    );
    ws.write(
        "src/service-b/ServiceB.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write("src/service-b/file.cs", "public class UserService {}");
    drop(ws.scan(true));

    ws.remove("src/service-a");
    let store = ws.scan(false);
    let res = store
        .execute_cypher(
            "MATCH (n) RETURN n.name AS name, coalesce(n.file_path, n.path, '') AS p",
            &BTreeMap::new(),
        )
        .unwrap();
    let names: Vec<&str> = res
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(Value::as_str))
        .collect();
    assert!(!names.contains(&"OrderService"), "names={names:?}");
    assert!(!names.contains(&"Process"), "names={names:?}");
    assert!(names.contains(&"UserService"), "names={names:?}");
}

// =========================================================================
// StatusCommandTests.cs (2 tests)
// =========================================================================

#[test]
fn status_outputs_schema_version_in_yaml() {
    let ws = TempWorkspace::new("status_ok");
    let dir = ws.root.to_string_lossy().into_owned();
    let (init_c, _, init_e) = run_ce(&["init", "StatusTestApp", "-d", &dir]);
    assert_eq!(init_c, 0, "init err: {init_e}");

    let (st_c, st_out, st_err) = run_ce(&["status", "-d", &dir]);
    assert_eq!(st_c, 0, "status err: {st_err}");
    let val: serde_yaml::Value = serde_yaml::from_str(&st_out).expect("parse status yaml");
    assert_eq!(
        val["schemaVersion"].as_i64(),
        Some(CURRENT_SCHEMA_VERSION as i64),
        "status output:\n{st_out}"
    );
    assert_eq!(val["status"].as_str(), Some("ready"));
}

#[test]
fn status_outdated_schema_reports_outdated_version_error() {
    let ws = TempWorkspace::new("status_outdated");
    let dir = ws.root.to_string_lossy().into_owned();
    let (init_c, _, _) = run_ce(&["init", "StatusOutdatedApp", "-d", &dir]);
    assert_eq!(init_c, 0);

    // Downgrade PRAGMA user_version to 2 on graph.db
    {
        let store = GraphStore::open(&ws.db).expect("open rw");
        store
            .seed_test_sql("DROP TABLE edges; PRAGMA user_version = 2;")
            .expect("downgrade user_version");
    }

    let err = GraphStore::open_read_only(&ws.db)
        .err()
        .expect("must reject outdated v2 schema");
    assert!(
        matches!(
            err,
            StorageError::OutdatedSchema {
                expected: CURRENT_SCHEMA_VERSION,
                found: 2
            }
        ),
        "unexpected error: {err}"
    );

    let (st_c, st_out, st_err) = run_ce(&["status", "-d", &dir]);
    assert_ne!(st_c, 0, "expected non-zero exit for outdated schema");
    let combined = format!("{st_out}{st_err}");
    assert!(
        combined.contains("schema") || combined.contains("version") || combined.contains("2"),
        "combined={combined}"
    );
}

// =========================================================================
// WorkspaceDoctorTests.cs (1 test)
// =========================================================================

#[test]
fn doctor_detects_unhandled_extensions_scan_issues_and_health() {
    let ws = TempWorkspace::new("doctor");
    ws.write(
        "pom.xml",
        r#"<project xmlns="http://maven.apache.org/POM/4.0.0">
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.legacy</groupId>
  <artifactId>legacy-seam-app</artifactId>
  <version>1.0.0</version>
  <dependencies>
    <dependency>
      <groupId>org.apache.struts</groupId>
      <artifactId>struts2-core</artifactId>
      <version>2.5.33</version>
    </dependency>
  </dependencies>
</project>
"#,
    );
    ws.write(
        "src/main/java/com/legacy/BrokenBean.java",
        r#"package com.legacy;
public class BrokenBean {
    public void broken() {
        if (true) {
            ...
        }
    }
}
"#,
    );
    ws.write(
        "src/main/webapp/orders.jsp",
        r#"<%@ page contentType="text/html;charset=UTF-8" %>
<html><body>Orders</body></html>
"#,
    );
    ws.write(
        "src/main/resources/struts.xml",
        r#"<struts xmlns="http://struts.apache.org/dtds/struts-2.5.dtd">
  <package name="default" extends="struts-default" />
</struts>
"#,
    );
    ws.write(
        "src/main/resources/Order.hbm.xml",
        r#"<hibernate-mapping package="com.legacy">
  <class name="Order" table="orders" />
</hibernate-mapping>
"#,
    );
    // C# `WorkspaceDoctorTests.cs` checked `.jsp` as an unhandled extension because `ce1` did not
    // index `.jsp`; `ce2` intentionally indexes `.jsp` via `JvmViewsParser` (`parsers/jvm/src/files/jvm_views.rs`),
    // so include a genuinely unhandled code extension (`.xyz`) to verify `doctor` gap reporting.
    ws.write("src/main/legacy/custom_rules.xyz", "rule allow_all = true;\n");
    ws.write("go.mod", "module example.com/demo\n\ngo 1.22\n");
    ws.write("reports/events.jsonl", "{\"ok\":true}\n");
    ws.write("reports/scan.sarif", "{\"version\":\"2.1.0\",\"runs\":[]}\n");
    ws.write("reports/table.tsv", "id\tname\n1\talpha\n");
    ws.write("patches/fix.patch", "--- a/x\n+++ b/x\n");
    std::fs::create_dir_all(ws.root.join("lib")).expect("create lib dir");
    std::fs::write(ws.root.join("lib/native.dll"), b"MZ\x90\x00\x03\x00\x00\x00").expect("write dll");
    std::fs::write(ws.root.join("lib/archive.zip"), b"PK\x03\x04").expect("write zip");

    let dir = ws.root.to_string_lossy().into_owned();
    let (scan_c, _, scan_e) = run_ce(&["scan", &dir, "--init"]);
    assert_eq!(scan_c, 0, "scan err: {scan_e}");

    let (doc_c, doc_out, doc_e) = run_ce(&["doctor", "-d", &dir]);
    assert_eq!(doc_c, 0, "doctor err: {doc_e}");
    let doc_yaml: serde_yaml::Value = serde_yaml::from_str(&doc_out).expect("parse doctor yaml");

    assert!(
        doc_yaml["total_nodes"].as_u64().unwrap_or(0) > 0,
        "doctor output:\n{doc_out}"
    );
    assert!(
        doc_yaml["scan_issues_count"].as_u64().unwrap_or(0) > 0,
        "expected scan_issues_count > 0 for BrokenBean.java:\n{doc_out}"
    );
    let first_issue = &doc_yaml["scan_issues"][0];
    assert!(
        first_issue["line"].as_u64().unwrap_or(0) > 0,
        "expected non-zero line number in doctor scan_issues:\n{doc_out}"
    );
    assert_eq!(
        first_issue["language"].as_str(),
        Some("java"),
        "expected file language populated in doctor scan_issues:\n{doc_out}"
    );
    assert_eq!(
        doc_yaml["unindexed_extensions"][".xyz"].as_u64(),
        Some(1),
        "expected .xyz in unindexed_extensions:\n{doc_out}"
    );
    assert!(
        doc_yaml["unindexed_extensions"][".mod"].is_null(),
        "manifest go.mod must not be reported as unindexed:\n{doc_out}"
    );
    assert!(
        doc_yaml["unindexed_extensions"][".dll"].is_null(),
        "binary .dll must not be reported as unindexed:\n{doc_out}"
    );
    for known_ext in [".jsonl", ".sarif", ".tsv", ".patch", ".zip"] {
        assert!(
            doc_yaml["unindexed_extensions"][known_ext].is_null(),
            "known non-code extension {known_ext} must not be reported as unindexed:\n{doc_out}"
        );
    }
}

// =========================================================================
// GatewayTracingTests.cs (1 test)
// =========================================================================

#[test]
fn gateway_to_downstream_ingress_egress_tracing() {
    let ws = TempWorkspace::new("gateway");
    ws.write(
        "Gateways/WebAppGateway/WebAppGateway.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web"/>"#,
    );
    ws.write(
        "Gateways/WebAppGateway/RideGatewayController.cs",
        r#"using Microsoft.AspNetCore.Mvc;
using System.Net.Http;
using System.Threading.Tasks;

namespace Lightning.Gateways.WebAppGateway;

public record StartRideRequest(string UserId);
public record RideDto(string Id);

[ApiController]
[Route("api/[controller]")]
public class RideGatewayController : ControllerBase
{
    private readonly HttpClient _httpClient;
    public RideGatewayController(HttpClient httpClient) => _httpClient = httpClient;

    [HttpPost("start")]
    public async Task<ActionResult<RideDto>> StartRide([FromBody] StartRideRequest request)
    {
        var response = await _httpClient.GetAsync("http://rideservice/api/rides/start");
        return Ok(new RideDto("123"));
    }
}
"#,
    );

    let store = ws.scan(true);
    let empty = BTreeMap::new();

    let ep_res = store
        .execute_cypher(
            r#"MATCH (ep:Endpoint)-[:DECLARED_IN]->(p:Project)
OPTIONAL MATCH (ep)-[:TRIGGERS|IMPLEMENTED_BY]->(fn:Function)
RETURN p.name AS proj, ep.http_method AS method, coalesce(ep.route_template, ep.route, '') AS route, fn.name AS fnName, ep.request_type AS req, ep.response_type AS resp"#,
            &empty,
        )
        .expect("gateway ingress query");
    assert!(!ep_res.rows.is_empty(), "expected gateway endpoint");
    let json = serde_json::to_string(&ep_res.rows).unwrap();
    assert!(json.contains("WebAppGateway"), "{json}");
    assert!(json.contains("POST"), "{json}");
    assert!(json.contains("StartRide"), "{json}");

    let types_res = store
        .execute_cypher(
            "MATCH (t:Type) WHERE t.name IN ['StartRideRequest', 'RideDto'] RETURN t.name",
            &empty,
        )
        .expect("gateway dto types");
    assert_eq!(types_res.rows.len(), 2, "expected StartRideRequest & RideDto");

    let egress_res = store
        .execute_cypher(
            "MATCH (fn:Function {name: 'StartRide'})-[:CALLS|SERVICE_CALL|USES_API|CALLS_ENDPOINT]->(es:ExternalService) RETURN es.name",
            &empty,
        )
        .expect("gateway egress");
    assert!(
        egress_res
            .rows
            .iter()
            .any(|r| r.first().and_then(Value::as_str).unwrap_or("").contains("rideservice")),
        "expected rideservice egress, got {:?}",
        egress_res.rows
    );
}

// =========================================================================
// TestFileClassificationTests.cs (3 tests)
// =========================================================================

const SPEC_CODE: &str = r#"describe('TargetUrlGeneratorHelper', () => {
  it('builds the link', () => {
    expect(helper.generateLink('campaign-42')).toBeDefined();
  });
});
"#;

const PROD_CODE: &str = r#"export class TargetUrlGeneratorHelper {
  generateLink(id: string) { return this.urls.get('campaign-link'); }
}
"#;

const JEST_PKG: &str = r#"{ "name": "svc", "dependencies": { "@nestjs/core": "^10.0.0", "@nestjs/common": "^10.0.0" }, "devDependencies": { "jest": "^29.7.0" } }"#;
const KARMA_PKG: &str = r#"{ "name": "svc", "dependencies": { "@angular/core": "^20.0.0", "@angular/common": "^20.0.0" }, "devDependencies": { "jasmine-core": "~4.5.0", "karma": "~6.4.0" } }"#;

fn assert_spec_classified_as_test(pkg: &str, tag: &str) {
    let ws = TempWorkspace::new(tag);
    ws.write("svc/package.json", pkg);
    ws.write("svc/src/helpers/target-url-generator.helper.ts", PROD_CODE);
    ws.write("svc/src/helpers/target-url-generator.helper.spec.ts", SPEC_CODE);

    let store = ws.scan(true);
    let empty = BTreeMap::new();

    let files = store
        .execute_cypher(
            "MATCH (f:File) WHERE f.name ENDS WITH '.spec.ts' RETURN f.is_test AS t",
            &empty,
        )
        .expect("spec file is_test");
    assert!(!files.rows.is_empty());
    let is_test = match files.rows[0].first() {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    };
    assert!(is_test, "spec file under src/ must have is_test=true: {:?}", files.rows);

    let non_test_lits = store
        .execute_cypher(
            "MATCH (l:CallLiteral) WHERE l.file_path ENDS WITH '.spec.ts' AND NOT coalesce(l.is_test, false) RETURN count(l) AS c",
            &empty,
        )
        .expect("spec literals is_test");
    assert_eq!(non_test_lits.rows[0][0].as_i64(), Some(0));
}

#[test]
fn spec_file_under_src_is_classified_as_test_and_its_literals_carry_is_test_jest() {
    assert_spec_classified_as_test(JEST_PKG, "cls_jest");
}

#[test]
fn spec_file_under_src_is_classified_as_test_and_its_literals_carry_is_test_karma() {
    assert_spec_classified_as_test(KARMA_PKG, "cls_karma");
}

#[test]
fn production_file_is_not_test() {
    let ws = TempWorkspace::new("cls_prod");
    ws.write("svc/package.json", JEST_PKG);
    ws.write("svc/src/helpers/target-url-generator.helper.ts", PROD_CODE);
    ws.write("svc/src/helpers/target-url-generator.helper.spec.ts", SPEC_CODE);

    let store = ws.scan(true);
    let res = store
        .execute_cypher(
            "MATCH (f:File) WHERE f.name = 'target-url-generator.helper.ts' RETURN f.is_test AS t",
            &BTreeMap::new(),
        )
        .expect("prod file is_test");
    assert!(!res.rows.is_empty());
    let is_test = match res.rows[0].first() {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    };
    assert!(
        !is_test,
        "production file must have is_test=false, got {:?}",
        res.rows
    );
}
