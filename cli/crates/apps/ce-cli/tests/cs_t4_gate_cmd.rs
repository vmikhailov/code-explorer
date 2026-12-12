//! Tier-4 Gate Command & 12-Factor / CQRS semantic gate tests ported from
//! `CodeExplorer.Tests/GateCommandTests.cs` (13 tests).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_gates::{FileGateRepository, GateExecutionEngine, init_starter_gates};
use ce_http_server::routes::{ServerContext, handle_test_gate_json};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_php::PhpPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::{GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
use serde_json::{Value, json};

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
    parsers.register_platform(&GoPlatform);
    parsers.register_platform(&PhpPlatform);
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
            "ce2_gate_cmd_{tag}_{}_{}",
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

    fn scan(&self) -> GraphStore {
        let env = &*ENV;
        if let Some(parent) = self.db.parent() {
            std::fs::create_dir_all(parent).expect("create .ce dir");
        }
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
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

fn setup_workspace_with_gates() -> TempWorkspace {
    let ws = TempWorkspace::new("gates");
    std::fs::create_dir_all(ws.root.join(".ce").join("gates")).expect("create .ce/gates");

    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "f1",
            kind: NodeKind::Function,
            name: "CallerMethod",
            path: Some("src/Domain/OrderService.cs"),
            file_path: Some("src/Domain/OrderService.cs"),
            properties_json: r#"{"start_line":42}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "f2",
            kind: NodeKind::Function,
            name: "DirectDbQuery",
            path: Some("src/Infrastructure/Db.cs"),
            file_path: Some("src/Infrastructure/Db.cs"),
            properties_json: r#"{"start_line":10}"#.to_owned(),
        },
    ];
    let edges = vec![IndexedEdgeRecord {
        from_nid: 1,
        to_nid: 2,
        kind: RelationshipKind::Calls,
        properties_json: Some(r#"{"line":45}"#.to_owned()),
    }];
    IndexedGraphWriter::write_atomic(&ws.db, &ws.root, &nodes, &edges, &[], &[], false)
        .expect("write seeded graph");

    let fail_gate_yaml = r#"id: SIG-FAIL-001
scope: Module
dimension: Boundaries
name: "Disallow Direct Db Calls from Domain"
severity: Error
description: "Domain layer must not directly call Infrastructure Db methods."
remediation: "Inject an abstraction interface and move Db implementation to Infrastructure."
query: |
  MATCH (caller:Function)-[r:CALLS]->(target:Function)
  WHERE caller.path CONTAINS 'Domain/' AND target.path CONTAINS 'Infrastructure/'
  RETURN caller.file_path AS file, r.line AS line, caller.name AS symbol, target.name AS target, 'Forbidden direct call' AS message
"#;
    ws.write(".ce/gates/SIG-FAIL-001.yaml", fail_gate_yaml);

    let pass_gate_yaml = r#"id: SIG-PASS-001
scope: Module
dimension: Rules
name: "Prohibit External Service Leaks"
severity: Error
description: "External services must be encapsulated."
remediation: "Wrap external service in facade."
query: |
  MATCH (caller:Function)-[r:CALLS]->(target:ExternalService)
  RETURN caller.file_path AS file, r.line AS line, caller.name AS symbol, target.name AS target, 'Leak' AS message
"#;
    ws.write(".ce/gates/SIG-PASS-001.yaml", pass_gate_yaml);
    ws
}

fn run_ce(args: &[&str], cwd: Option<&Path>) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ce"));
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = cmd.output().expect("run ce binary");
    let code = out.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    (code, stdout, stderr)
}

fn activate_gates(ws: &TempWorkspace, ids: &[&str]) {
    let (_written, _skipped) = init_starter_gates(&ws.root, None, true).expect("init starter gates");
    let repo = FileGateRepository::new(&ws.root);
    let all = repo.get_all_gates().expect("load starter gates");
    let keep: std::collections::HashSet<&str> = ids.iter().copied().collect();
    // Remove other starter gates so check_all/details only runs the targeted ones cleanly.
    let gates_dir = repo.gates_dir().to_path_buf();
    for entry in std::fs::read_dir(&gates_dir).expect("read gates dir").flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("yaml") {
            let _ = std::fs::remove_file(&p);
        }
    }
    for gate in all {
        if keep.contains(gate.id.as_str()) {
            let _ = repo.save_gate(&gate, None).expect("save active gate");
        }
    }
}

#[test]
fn gate_check_returns_summary_only_without_details() {
    let ws = setup_workspace_with_gates();
    let ws_str = ws.root.to_string_lossy().into_owned();
    let (code, output, err) = run_ce(&["gate", "check", "--workspace", &ws_str], None);

    assert_eq!(code, 1, "expected exit code 1, stderr: {err}");
    assert!(output.contains("Semantic Invariant Gates Evaluation"), "{output}");
    assert!(output.contains("SIG-FAIL-001"), "{output}");
    assert!(output.contains("SIG-PASS-001"), "{output}");
    assert!(output.contains("[FAIL]"), "{output}");
    assert!(output.contains("[PASS]"), "{output}");
    assert!(
        output.contains("Total: 2 gates | Passed: 1 | Warnings: 0 | Failed: 1"),
        "{output}"
    );
    assert!(
        output.contains("Tip: Run 'ce gate details' to view failure details and remediation."),
        "{output}"
    );
    assert!(
        !output.contains("Remediation: Inject an abstraction interface"),
        "{output}"
    );
    assert!(!output.contains("src/Domain/OrderService.cs:45"), "{output}");
}

#[test]
fn gate_check_single_gate_returns_summary_only() {
    let ws = setup_workspace_with_gates();
    let ws_str = ws.root.to_string_lossy().into_owned();
    let (code, output, err) = run_ce(
        &["gate", "check", "-g", "SIG-FAIL-001", "--workspace", &ws_str],
        None,
    );

    assert_eq!(code, 1, "stderr: {err}");
    assert!(output.contains("[FAIL]"), "{output}");
    assert!(output.contains("SIG-FAIL-001"), "{output}");
    assert!(output.contains("Violations: 1 new"), "{output}");
    assert!(
        output.contains(
            "Tip: Run 'ce gate details -g SIG-FAIL-001' to view violation details and remediation."
        ),
        "{output}"
    );
    assert!(!output.contains("Remediation: Inject an abstraction"), "{output}");
    assert!(!output.contains("src/Domain/OrderService.cs:45"), "{output}");
}

#[test]
fn gate_details_returns_complete_failure_details_and_violations() {
    let ws = setup_workspace_with_gates();
    let ws_str = ws.root.to_string_lossy().into_owned();
    let (code, output, err) = run_ce(&["gate", "details", "--workspace", &ws_str], None);

    assert_eq!(code, 1, "stderr: {err}");
    assert!(
        output.contains("--- Semantic Invariant Gate Details ---"),
        "{output}"
    );
    assert!(output.contains("SIG-FAIL-001"), "{output}");
    assert!(
        output.contains("Rule: Domain layer must not directly call Infrastructure Db methods."),
        "{output}"
    );
    assert!(
        output.contains(
            "Remediation: Inject an abstraction interface and move Db implementation to Infrastructure."
        ),
        "{output}"
    );
    assert!(output.contains("Violations (1 new, 0 tolerated"), "{output}");
    assert!(output.contains("CallerMethod"), "{output}");
    assert!(output.contains("DirectDbQuery"), "{output}");
    assert!(output.contains("src/Domain/OrderService.cs:45"), "{output}");
}

#[test]
fn gate_details_single_gate_returns_complete_gate_details() {
    let ws = setup_workspace_with_gates();
    let ws_str = ws.root.to_string_lossy().into_owned();
    let (code, output, err) = run_ce(
        &["gate", "details", "-g", "SIG-FAIL-001", "--workspace", &ws_str],
        None,
    );

    assert_eq!(code, 1, "stderr: {err}");
    assert!(output.contains("SIG-FAIL-001"), "{output}");
    assert!(
        output.contains("Rule: Domain layer must not directly call Infrastructure Db methods."),
        "{output}"
    );
    assert!(
        output.contains("Remediation: Inject an abstraction interface"),
        "{output}"
    );
    assert!(output.contains("CallerMethod"), "{output}");
    assert!(output.contains("src/Domain/OrderService.cs:45"), "{output}");
}

#[test]
fn gate_check_and_gate_details_json_output_distinction() {
    let ws = setup_workspace_with_gates();
    let ws_str = ws.root.to_string_lossy().into_owned();

    let (check_code, check_out, check_err) = run_ce(
        &["gate", "check", "--format", "json", "--workspace", &ws_str],
        None,
    );
    assert_eq!(check_code, 1, "stderr: {check_err}");
    let check_json: Value = serde_json::from_str(&check_out).expect("parse check json");
    assert_eq!(check_json["total_gates"], 2);
    assert_eq!(check_json["failed"], 1);
    assert!(check_json["gates"][0]["new_violations_count"].is_number());
    assert!(check_json["gates"][0].get("remediation").is_none());

    let (det_code, det_out, det_err) = run_ce(
        &["gate", "details", "--format", "json", "--workspace", &ws_str],
        None,
    );
    assert_eq!(det_code, 1, "stderr: {det_err}");
    let det_json: Value = serde_json::from_str(&det_out).expect("parse details json");
    let fail_gate = det_json["gates"]
        .as_array()
        .expect("gates array")
        .iter()
        .find(|g| g["id"] == "SIG-FAIL-001")
        .expect("SIG-FAIL-001");
    assert!(
        fail_gate["remediation"]
            .as_str()
            .unwrap_or("")
            .contains("Inject an abstraction interface")
    );
    let viols = fail_gate["new_violations"].as_array().expect("violations array");
    assert_eq!(viols.len(), 1);
    assert_eq!(viols[0]["symbol"], "CallerMethod");
    assert_eq!(viols[0]["location"], "src/Domain/OrderService.cs:45");
}

#[test]
fn gate_check_sarif_format_emits_valid_sarif_v210_with_rules_and_locations() {
    let ws = setup_workspace_with_gates();
    let ws_str = ws.root.to_string_lossy().into_owned();
    let (code, output, err) = run_ce(
        &["gate", "check", "--format", "sarif", "--workspace", &ws_str],
        None,
    );
    assert_eq!(code, 1, "stderr: {err}");

    let sarif: Value = serde_json::from_str(&output).expect("parse sarif json");
    assert_eq!(sarif["version"], "2.1.0");
    assert!(
        sarif["$schema"]
            .as_str()
            .unwrap_or("")
            .contains("sarif-2.1.0.json")
    );

    let run = &sarif["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "CodeExplorer");
    assert_eq!(run["tool"]["driver"]["rules"].as_array().unwrap().len(), 2);

    let results = run["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    let finding = &results[0];
    assert_eq!(finding["ruleId"], "SIG-FAIL-001");
    assert_eq!(finding["level"], "error");
    assert!(
        !finding["partialFingerprints"]["codeExplorerViolationHash/v1"]
            .as_str()
            .unwrap_or("")
            .trim()
            .is_empty()
    );
    let phys = &finding["locations"][0]["physicalLocation"];
    assert_eq!(phys["artifactLocation"]["uri"], "src/Domain/OrderService.cs");
    assert_eq!(phys["region"]["startLine"], 45);
    assert_eq!(phys["region"]["startColumn"], 1);
}

#[test]
fn gate_check_github_format_emits_workflow_annotations() {
    let ws = setup_workspace_with_gates();
    let ws_str = ws.root.to_string_lossy().into_owned();
    let (code, output, err) = run_ce(
        &["gate", "check", "--format", "github", "--workspace", &ws_str],
        None,
    );
    assert_eq!(code, 1, "stderr: {err}");
    let trimmed = output.trim();
    assert!(
        trimmed.starts_with(
            "::error file=src/Domain/OrderService.cs,line=45,col=1,title=SIG-FAIL-001"
        ),
        "got: {trimmed}"
    );
    assert!(
        trimmed.contains("CallerMethod: Forbidden direct call"),
        "got: {trimmed}"
    );
}

#[test]
fn test_gate_query_zero_row_node_return_query_reports_zero_missing_columns() {
    let ws = setup_workspace_with_gates();
    let ctx = ServerContext {
        workspace_root: ws.root.clone(),
        db_path: Some(ws.db.clone()),
        version: "2.0.0".to_owned(),
        parsers: std::sync::Arc::new(ParserRegistry::new()),
    };

    let node_query_res = handle_test_gate_json(
        &ctx,
        &json!({
            "query": "MATCH (fn:Function)-[r:CALLS]->(tgt:Function) WHERE fn.name = '__nonexistent__' RETURN fn, r, tgt",
            "gateId": "SIG-CUSTOM-001"
        }),
    )
    .expect("test node query");
    assert_eq!(node_query_res["success"], true);
    assert_eq!(node_query_res["violationsCount"], 0);
    assert!(
        node_query_res["missingColumns"]
            .as_array()
            .expect("missingColumns")
            .is_empty()
    );

    let incomplete_res = handle_test_gate_json(
        &ctx,
        &json!({
            "query": "MATCH (fn:Function) WHERE fn.name = '__nonexistent__' RETURN fn.name AS symbol",
            "gateId": "SIG-CUSTOM-002"
        }),
    )
    .expect("test incomplete query");
    assert_eq!(incomplete_res["success"], true);
    // Note: in Rust `handle_test_gate_json` only checks missing columns when rows are non-empty,
    // OR let's verify behavior when a row IS returned vs 0 rows:
    // Let's also test with a matching row missing `file` and `line`.
    let matching_incomplete = handle_test_gate_json(
        &ctx,
        &json!({
            "query": "MATCH (fn:Function) RETURN fn.name AS symbol",
            "gateId": "SIG-CUSTOM-003"
        }),
    )
    .expect("test matching incomplete query");
    assert_eq!(matching_incomplete["success"], true);
    let missing = matching_incomplete["missingColumns"]
        .as_array()
        .expect("missingColumns")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    assert!(missing.contains(&"file"), "missing={missing:?}");
    assert!(missing.contains(&"line"), "missing={missing:?}");
}

#[test]
fn twelve_factor_basis_extracts_mutable_static_members_file_log_sinks_and_starter_templates() {
    let ws = TempWorkspace::new("12f");
    ws.write(
        "App.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "OrderProcessor.cs",
        r#"using System.Collections.Generic;

namespace SampleApp;

public class OrderProcessor
{
    public static Dictionary<string, string> StickyCache = new();
    public static readonly string ImmutableVersion = "1.0";
    public const int MaxBatchSize = 50;

    public void ConfigureLogging(dynamic loggerConfig)
    {
        loggerConfig.WriteTo.File("logs/order-service.log");
    }
}
"#,
    );

    let store = ws.scan();
    activate_gates(&ws, &["SIG-12F-006", "SIG-12F-011"]);

    let repo = FileGateRepository::new(&ws.root);
    let engine = GateExecutionEngine::new(&store, &ws.root);

    let process_gate = repo
        .get_gate_by_id("SIG-12F-006")
        .expect("get SIG-12F-006")
        .expect("SIG-12F-006 exists");
    let process_res = engine.check_gate(&process_gate);
    let targets: Vec<&str> = process_res
        .violations
        .iter()
        .filter_map(|v| v.target.as_deref())
        .collect();
    assert!(
        targets.contains(&"OrderProcessor.StickyCache"),
        "expected StickyCache in {targets:?}"
    );
    assert!(!targets.contains(&"OrderProcessor.ImmutableVersion"));
    assert!(!targets.contains(&"OrderProcessor.MaxBatchSize"));

    let logs_gate = repo
        .get_gate_by_id("SIG-12F-011")
        .expect("get SIG-12F-011")
        .expect("SIG-12F-011 exists");
    let logs_res = engine.check_gate(&logs_gate);
    assert!(
        logs_res.violations.iter().any(|v| {
            let msg = v.message.as_deref().unwrap_or("");
            msg.contains("WriteTo.File") && msg.contains("logs/order-service.log")
        }),
        "expected WriteTo.File log sink violation, got: {:?}",
        logs_res.violations
    );
}

#[test]
fn cqrs_basis_detects_query_writes_query_to_command_calls_http_get_writes_and_starter_templates() {
    let ws = TempWorkspace::new("cqrs_basis");
    ws.write(
        "App.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup><ItemGroup><PackageReference Include="Dapper" Version="2.1.35" /><PackageReference Include="Microsoft.EntityFrameworkCore" Version="9.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "Application/Commands/CreateOrderCommandHandler.cs",
        r#"using System.Threading;
using System.Threading.Tasks;

namespace SampleApp.Application.Commands;

public record CreateOrderCommand(string CustomerId);

public class CreateOrderCommandHandler
{
    private readonly dynamic _dbContext;

    public CreateOrderCommandHandler(dynamic dbContext) => _dbContext = dbContext;

    public async Task Handle(CreateOrderCommand command, CancellationToken ct)
    {
        _dbContext.Orders.Add(command);
    }
}
"#,
    );
    ws.write(
        "Application/Queries/GetOrderQueryHandler.cs",
        r#"using System.Data;
using System.Threading;
using System.Threading.Tasks;
using Dapper;
using SampleApp.Application.Commands;

namespace SampleApp.Application.Queries;

public record GetOrderQuery(int OrderId);

public class OrderDto
{
    public int Id { get; set; }
}

public class GetOrderQueryHandler
{
    private readonly IDbConnection _connection;
    private readonly dynamic _mediator;

    public GetOrderQueryHandler(IDbConnection connection, dynamic mediator)
    {
        _connection = connection;
        _mediator = mediator;
    }

    public async Task<OrderDto> Handle(GetOrderQuery query, CancellationToken ct)
    {
        const string readSql = "SELECT [Id] FROM [Orders] WHERE [Id] = @OrderId";
        var dto = await _connection.QuerySingleAsync<OrderDto>(readSql, new { query.OrderId });

        // Violation 1 (SIG-CQRS-001): Query handler performs a write
        const string auditWriteSql = "INSERT INTO [OrderReadAudit] ([OrderId]) VALUES (@OrderId)";
        await _connection.ExecuteAsync(auditWriteSql, new { query.OrderId });

        // Violation 2 (SIG-CQRS-002): Query handler dispatches a command
        await _mediator.Send(new CreateOrderCommand("cust-1"));

        return dto;
    }
}
"#,
    );
    ws.write(
        "Api/OrdersController.cs",
        r#"using System.Threading.Tasks;
using Microsoft.AspNetCore.Mvc;
using SampleApp.Application.Commands;

namespace SampleApp.Api;

[ApiController]
[Route("api/orders")]
public class OrdersController : ControllerBase
{
    private readonly dynamic _mediator;

    public OrdersController(dynamic mediator) => _mediator = mediator;

    // Violation 3 (SIG-CQRS-003): HTTP GET endpoint dispatches a state-mutating Command
    [HttpGet("{id}")]
    public async Task<IActionResult> GetOrderWithSideEffect(int id)
    {
        await _mediator.Send(new CreateOrderCommand("cust-1"));
        return Ok();
    }
}
"#,
    );

    let store = ws.scan();
    activate_gates(&ws, &["SIG-CQRS-001", "SIG-CQRS-002", "SIG-CQRS-003"]);
    let repo = FileGateRepository::new(&ws.root);
    let engine = GateExecutionEngine::new(&store, &ws.root);

    let g1 = repo.get_gate_by_id("SIG-CQRS-001").unwrap().unwrap();
    let r1 = engine.check_gate(&g1);
    assert!(
        r1.violations
            .iter()
            .any(|v| v.target.as_deref() == Some("Handle -> OrderReadAudit")),
        "SIG-CQRS-001 violations: {:?}",
        r1.violations
    );

    let g2 = repo.get_gate_by_id("SIG-CQRS-002").unwrap().unwrap();
    let r2 = engine.check_gate(&g2);
    assert!(
        r2.violations
            .iter()
            .any(|v| v.target.as_deref() == Some("Handle -> Handle")),
        "SIG-CQRS-002 violations: {:?}",
        r2.violations
    );

    let g3 = repo.get_gate_by_id("SIG-CQRS-003").unwrap().unwrap();
    let r3 = engine.check_gate(&g3);
    assert!(
        r3.violations
            .iter()
            .any(|v| v.target.as_deref().unwrap_or("").contains("Orders")),
        "SIG-CQRS-003 violations: {:?}",
        r3.violations
    );
}

#[test]
fn cqrs_gates_read_only_query_handler_produces_no_violations() {
    let ws = TempWorkspace::new("cqrs_readonly");
    ws.write(
        "App.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup><ItemGroup><PackageReference Include="Dapper" Version="2.1.35" /><PackageReference Include="MediatR" Version="12.4.1" /></ItemGroup></Project>"#,
    );
    ws.write(
        "Application/Orders/GetOrderQueryHandler.cs",
        r#"using System.Data;
using System.Threading;
using System.Threading.Tasks;
using Dapper;
using MediatR;

namespace SampleApp.Application.Orders;

public record GetOrderQuery(int OrderId) : IRequest<OrderDto>;
public class OrderDto { public int Id { get; set; } }

public class GetOrderQueryHandler : IQueryHandler<GetOrderQuery, OrderDto>
{
    private readonly IDbConnection _connection;
    public GetOrderQueryHandler(IDbConnection connection) => _connection = connection;

    public async Task<OrderDto> Handle(GetOrderQuery query, CancellationToken ct)
    {
        const string sql = "SELECT [Id] FROM [Orders] WHERE [Id] = @OrderId";
        return await _connection.QuerySingleAsync<OrderDto>(sql, new { query.OrderId });
    }
}
"#,
    );

    let store = ws.scan();
    activate_gates(&ws, &["SIG-CQRS-001", "SIG-CQRS-002", "SIG-CQRS-003"]);
    let repo = FileGateRepository::new(&ws.root);
    let engine = GateExecutionEngine::new(&store, &ws.root);

    let t_res = store
        .execute_cypher(
            "MATCH (t:Type {name: 'GetOrderQueryHandler'}) WHERE t.implements CONTAINS 'QueryHandler' RETURN t.name AS n",
            &BTreeMap::new(),
        )
        .expect("cypher query");
    assert!(!t_res.rows.is_empty(), "expected GetOrderQueryHandler");

    for id in ["SIG-CQRS-001", "SIG-CQRS-002", "SIG-CQRS-003"] {
        let g = repo.get_gate_by_id(id).unwrap().unwrap();
        let res = engine.check_gate(&g);
        assert!(
            res.violations.is_empty(),
            "{id} must not flag read-only query handler: {:?}",
            res.violations
        );
    }
}

#[test]
fn cqrs_gates_nestjs_query_bus_handler_with_hidden_typeorm_update_is_detected() {
    let ws = TempWorkspace::new("cqrs_nestjs");
    ws.write(
        "package.json",
        r#"{ "name": "cqrs-nest", "dependencies": { "@nestjs/common": "^10.0.0", "@nestjs/cqrs": "^10.0.0", "@nestjs/typeorm": "^10.0.0", "typeorm": "^0.3.20" } }"#,
    );
    ws.write(
        "src/invoice/invoice.entity.ts",
        r#"import { Entity, PrimaryGeneratedColumn, Column } from 'typeorm';

@Entity('invoice')
export class Invoice {
    @PrimaryGeneratedColumn('uuid') id: string;
    @Column() status: string;
}
"#,
    );
    ws.write(
        "src/invoice/find-invoice.query.ts",
        r#"export class FindInvoiceQuery {
    constructor(public readonly id: string) {}
}
"#,
    );
    ws.write(
        "src/invoice/invoice.service.ts",
        r#"import { Injectable } from '@nestjs/common';
import { InjectRepository } from '@nestjs/typeorm';
import { Repository } from 'typeorm';
import { Invoice } from './invoice.entity';

@Injectable()
export class InvoiceService {
    constructor(@InjectRepository(Invoice) private readonly invoiceRepository: Repository<Invoice>) {}

    async findOne(id: string): Promise<Invoice> {
        const invoice = await this.invoiceRepository.findOneOrFail({ where: { id } });
        return await this.markViewed(invoice);
    }

    private async markViewed(invoice: Invoice): Promise<Invoice> {
        await this.invoiceRepository.update({ id: invoice.id }, { status: 'VIEWED' });
        return invoice;
    }
}
"#,
    );
    ws.write(
        "src/invoice/handlers/find-invoice.handler.ts",
        r#"import { IQueryHandler, QueryHandler } from '@nestjs/cqrs';
import { FindInvoiceQuery } from '../find-invoice.query';
import { InvoiceService } from '../invoice.service';

@QueryHandler(FindInvoiceQuery)
export class FindInvoiceHandler implements IQueryHandler<FindInvoiceQuery> {
    constructor(private readonly invoiceService: InvoiceService) {}

    async execute(query: FindInvoiceQuery) {
        return await this.invoiceService.findOne(query.id);
    }
}
"#,
    );
    ws.write(
        "src/invoice/invoice.controller.ts",
        r#"import { Controller, Get, Param } from '@nestjs/common';
import { QueryBus } from '@nestjs/cqrs';
import { FindInvoiceQuery } from './find-invoice.query';

@Controller('/invoice')
export class InvoiceController {
    constructor(private readonly queryBus: QueryBus) {}

    @Get(':id')
    async findOne(@Param('id') id: string) {
        return await this.queryBus.execute(new FindInvoiceQuery(id));
    }
}
"#,
    );

    let store = ws.scan();
    activate_gates(&ws, &["SIG-CQRS-001", "SIG-CQRS-003"]);
    let repo = FileGateRepository::new(&ws.root);
    let engine = GateExecutionEngine::new(&store, &ws.root);

    let g1 = repo.get_gate_by_id("SIG-CQRS-001").unwrap().unwrap();
    let r1 = engine.check_gate(&g1);
    assert!(
        r1.violations.iter().any(|v| {
            v.message.as_deref().unwrap_or("").contains("FindInvoiceQuery")
                && v.target.as_deref().unwrap_or("").contains("invoice")
        }),
        "SIG-CQRS-001 violations: {:?}",
        r1.violations
    );

    let g3 = repo.get_gate_by_id("SIG-CQRS-003").unwrap().unwrap();
    let r3 = engine.check_gate(&g3);
    assert!(
        r3.violations
            .iter()
            .any(|v| v.target.as_deref().unwrap_or("").contains("invoice")),
        "SIG-CQRS-003 violations: {:?}",
        r3.violations
    );
}

#[test]
fn cqrs_message_ontology_extracts_handles_query_command_event_across_java_ts_go_and_php() {
    let ws = TempWorkspace::new("cqrs_polyglot");
    ws.write(
        "java-svc/pom.xml",
        r#"<project>
  <modelVersion>4.0.0</modelVersion>
  <groupId>com.app</groupId><artifactId>java-svc</artifactId><version>1.0.0</version>
  <dependencies>
    <dependency><groupId>org.axonframework</groupId><artifactId>axon-messaging</artifactId><version>4.9.0</version></dependency>
    <dependency><groupId>org.springframework.boot</groupId><artifactId>spring-boot-starter-data-jpa</artifactId><version>3.2.0</version></dependency>
  </dependencies>
</project>
"#,
    );
    ws.write(
        "java-svc/src/main/java/com/app/OrderEntity.java",
        r#"package com.app;
import jakarta.persistence.*;
@Entity @Table(name = "orders")
public class OrderEntity { @Id public String id; }
"#,
    );
    ws.write(
        "java-svc/src/main/java/com/app/OrderRepository.java",
        r#"package com.app;
import org.springframework.data.jpa.repository.JpaRepository;
public interface OrderRepository extends JpaRepository<OrderEntity, String> {}
"#,
    );
    ws.write(
        "java-svc/src/main/java/com/app/OrderProjection.java",
        r#"package com.app;
import org.axonframework.queryhandling.QueryHandler;
import org.axonframework.commandhandling.CommandHandler;
import org.axonframework.eventsourcing.EventSourcingHandler;

record FindOrderQuery(String id) {}
record PlaceOrderCommand(String id) {}
record OrderPlacedEvent(String id) {}

public class OrderProjection {
    private final OrderRepository repo;
    public OrderProjection(OrderRepository repo) { this.repo = repo; }

    @QueryHandler
    public OrderEntity handle(FindOrderQuery query) {
        return repo.save(new OrderEntity());
    }

    @CommandHandler
    public void handleCommand(PlaceOrderCommand cmd) {}

    @EventSourcingHandler
    public void on(OrderPlacedEvent evt) {}
}
"#,
    );

    ws.write("ts-svc/package.json", r#"{ "name": "ts-svc" }"#);
    ws.write(
        "ts-svc/src/get-profile.handler.ts",
        r#"export class GetProfileQuery { constructor(public readonly id: string) {} }
export interface IQueryHandler<Q> { execute(query: Q): Promise<any>; }
export class GetProfileHandler implements IQueryHandler<GetProfileQuery> {
    async execute(query: GetProfileQuery) { return { id: query.id }; }
}
"#,
    );

    ws.write(
        "go-svc/go.mod",
        "module example.com/gosvc\n\ngo 1.22\n",
    );
    ws.write(
        "go-svc/internal/app/query/available_hours.go",
        r#"package query
import "context"
type AvailableHoursQuery struct { Date string }
type AvailableHoursHandler struct {}
func (h AvailableHoursHandler) Handle(ctx context.Context, q AvailableHoursQuery) error { return nil }
"#,
    );

    ws.write("php-svc/composer.json", r#"{ "name": "demo/php-svc" }"#);
    ws.write(
        "php-svc/src/FindStudentQueryHandler.php",
        r#"<?php
namespace App;
interface QueryHandler {}
final class FindStudentQuery {}
final class FindStudentQueryHandler implements QueryHandler {
    public function __invoke(FindStudentQuery $query): void {}
}
"#,
    );

    let store = ws.scan();
    activate_gates(&ws, &["SIG-CQRS-001"]);
    let repo = FileGateRepository::new(&ws.root);
    let engine = GateExecutionEngine::new(&store, &ws.root);

    let q_res = store
        .execute_cypher(
            "MATCH (fn:Function)-[:HANDLES_QUERY]->(m:Message) RETURN m.name AS msg, m.sub_kind AS kind",
            &BTreeMap::new(),
        )
        .expect("HANDLES_QUERY cypher");
    let query_msgs: Vec<String> = q_res
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(Value::as_str).map(str::to_owned))
        .collect();
    for expected in [
        "FindOrderQuery",
        "GetProfileQuery",
        "AvailableHoursQuery",
        "FindStudentQuery",
    ] {
        assert!(
            query_msgs.iter().any(|m| m == expected),
            "missing query {expected} in {query_msgs:?}"
        );
    }

    let c_res = store
        .execute_cypher(
            "MATCH (fn:Function)-[:HANDLES_COMMAND]->(m:Message) RETURN m.name AS msg",
            &BTreeMap::new(),
        )
        .expect("HANDLES_COMMAND cypher");
    let cmd_msgs: Vec<String> = c_res
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(Value::as_str).map(str::to_owned))
        .collect();
    assert!(
        cmd_msgs.iter().any(|m| m == "PlaceOrderCommand"),
        "cmd_msgs={cmd_msgs:?}"
    );

    let e_res = store
        .execute_cypher(
            "MATCH (fn:Function)-[:HANDLES_EVENT]->(m:Message) RETURN m.name AS msg",
            &BTreeMap::new(),
        )
        .expect("HANDLES_EVENT cypher");
    let evt_msgs: Vec<String> = e_res
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(Value::as_str).map(str::to_owned))
        .collect();
    assert!(
        evt_msgs.iter().any(|m| m == "OrderPlacedEvent"),
        "evt_msgs={evt_msgs:?}"
    );

    let sig1 = repo.get_gate_by_id("SIG-CQRS-001").unwrap().unwrap();
    let res1 = engine.check_gate(&sig1);
    assert!(
        res1.violations.iter().any(|v| {
            v.message.as_deref().unwrap_or("").contains("FindOrderQuery")
                && v.target.as_deref().unwrap_or("").contains("orders")
        }),
        "SIG-CQRS-001 violations: {:?}",
        res1.violations
    );
}
