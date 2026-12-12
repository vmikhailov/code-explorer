//! Tier-4 Rust, Complexity, and Security Semantic Invariant Gate tests ported from:
//! - `RustSemanticInvariantGateTests.cs` (4 tests)
//! - `PolynomialComplexityGateTests.cs` (1 test)
//! - `SecurityAuthzOntologyAndGatesTests.cs` (1 test)
//! - `SecurityAndProtocolTests.cs` (4 tests)

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_gates::{
    FileGateRepository, GateCheckStatus, GateExecutionEngine, RatchetService, SemanticGate,
    starter_gate_catalog,
};
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_rust::RustPlatform;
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
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_rust_sec_gates_{tag}_{}_{}",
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

struct OwnedNode {
    nid: i64,
    id: String,
    kind: NodeKind,
    name: String,
    path: Option<String>,
    file_path: Option<String>,
    properties_json: String,
}

struct SeedBuilder {
    nodes: Vec<OwnedNode>,
    edges: Vec<IndexedEdgeRecord>,
}

impl SeedBuilder {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
        }
    }

    fn add_node(
        &mut self,
        id: &str,
        kind: NodeKind,
        name: &str,
        path: Option<&str>,
        file_path: Option<&str>,
        props: Value,
    ) -> i64 {
        let nid = (self.nodes.len() + 1) as i64;
        self.nodes.push(OwnedNode {
            nid,
            id: id.to_owned(),
            kind,
            name: name.to_owned(),
            path: path.map(str::to_owned),
            file_path: file_path.map(str::to_owned),
            properties_json: props.to_string(),
        });
        nid
    }

    fn add_edge(&mut self, from_nid: i64, to_nid: i64, kind: RelationshipKind) {
        self.edges.push(IndexedEdgeRecord {
            from_nid,
            to_nid,
            kind,
            properties_json: None,
        });
    }

    fn build(&self, ws: &TempWorkspace, db_name: &str) -> GraphStore {
        let db_path = ws.root.join(db_name);
        let recs: Vec<IndexedNodeRecord<'_>> = self
            .nodes
            .iter()
            .map(|n| IndexedNodeRecord {
                nid: n.nid,
                id: &n.id,
                kind: n.kind,
                name: &n.name,
                path: n.path.as_deref(),
                file_path: n.file_path.as_deref(),
                properties_json: n.properties_json.clone(),
            })
            .collect();
        IndexedGraphWriter::write_atomic(&db_path, &ws.root, &recs, &self.edges, &[], &[], false)
            .expect("write seeded db");
        GraphStore::open_read_only(&db_path).expect("open seeded db")
    }
}

fn starter_gate(id: &str) -> SemanticGate {
    starter_gate_catalog()
        .into_iter()
        .find(|g| g.id.eq_ignore_ascii_case(id))
        .unwrap_or_else(|| panic!("starter gate {id} must exist"))
}

// =========================================================================
// RustSemanticInvariantGateTests.cs (4 tests)
// =========================================================================

#[test]
fn gate_sig_r_s_001_detects_unsafe_code_outside_sys_boundary() {
    let ws = TempWorkspace::new("sig_r_s_001");
    let mut b = SeedBuilder::new();
    let p_auth = b.add_node(
        "p:auth-service",
        NodeKind::Project,
        "auth-service",
        Some("crates/auth-service"),
        None,
        json!({}),
    );
    let f_auth = b.add_node(
        "f:auth_main",
        NodeKind::File,
        "main.rs",
        Some("crates/auth-service/src/main.rs"),
        Some("crates/auth-service/src/main.rs"),
        json!({}),
    );
    let fn_decrypt = b.add_node(
        "fn:decrypt_raw",
        NodeKind::Function,
        "decrypt_raw",
        Some("crates/auth-service/src/main.rs"),
        Some("crates/auth-service/src/main.rs"),
        json!({ "is_unsafe": true, "is_test": false, "start_line": 42 }),
    );
    let p_sys = b.add_node(
        "p:crypto-sys",
        NodeKind::Project,
        "crypto-sys",
        Some("crates/crypto-sys"),
        None,
        json!({}),
    );
    let f_sys = b.add_node(
        "f:crypto_lib",
        NodeKind::File,
        "lib.rs",
        Some("crates/crypto-sys/src/lib.rs"),
        Some("crates/crypto-sys/src/lib.rs"),
        json!({}),
    );
    let fn_ffi = b.add_node(
        "fn:ffi_call",
        NodeKind::Function,
        "ffi_call",
        Some("crates/crypto-sys/src/lib.rs"),
        Some("crates/crypto-sys/src/lib.rs"),
        json!({ "is_unsafe": true, "is_test": false, "start_line": 10 }),
    );
    let fn_test = b.add_node(
        "fn:test_unsafe",
        NodeKind::Function,
        "test_unsafe",
        Some("crates/auth-service/src/main.rs"),
        Some("crates/auth-service/src/main.rs"),
        json!({ "is_unsafe": true, "is_test": true, "start_line": 99 }),
    );

    b.add_edge(p_auth, f_auth, RelationshipKind::Contains);
    b.add_edge(fn_decrypt, f_auth, RelationshipKind::DeclaredIn);
    b.add_edge(fn_test, f_auth, RelationshipKind::DeclaredIn);
    b.add_edge(p_sys, f_sys, RelationshipKind::Contains);
    b.add_edge(fn_ffi, f_sys, RelationshipKind::DeclaredIn);

    let store = b.build(&ws, "graph_unsafe.db");
    let repo = FileGateRepository::new(&ws.root);
    let engine = GateExecutionEngine::with_repository(&store, repo.clone());
    let gate = starter_gate("SIG-R-S-001");

    let res1 = engine.check_gate(&gate);
    assert_eq!(res1.status, GateCheckStatus::FailedNew);
    assert_eq!(res1.violations.len(), 1);
    assert_eq!(res1.violations[0].symbol.as_deref(), Some("decrypt_raw"));
    assert!(
        res1.violations[0]
            .message
            .as_deref()
            .unwrap_or("")
            .contains("decrypt_raw")
    );

    let baseline = RatchetService::create_updated_baseline(&gate, &res1.violations, None);
    repo.save_baseline(&baseline, &gate).expect("save baseline");

    let res2 = engine.check_gate(&gate);
    assert_eq!(res2.status, GateCheckStatus::PassedTolerated);
    assert!(res2.new_violations.is_empty());
    assert_eq!(res2.tolerated_violations.len(), 1);
}

#[test]
fn gate_sig_r_a_001_detects_clean_architecture_boundary_violations() {
    let ws = TempWorkspace::new("sig_r_a_001");
    let mut b = SeedBuilder::new();
    let p_dom = b.add_node(
        "p:domain-models",
        NodeKind::Project,
        "domain-models",
        Some("crates/domain-models"),
        None,
        json!({}),
    );
    let p_inf = b.add_node(
        "p:infra-service",
        NodeKind::Project,
        "infra-service",
        Some("crates/infra-service"),
        None,
        json!({}),
    );
    let pkg_axum = b.add_node(
        "pkg:axum",
        NodeKind::Package,
        "axum",
        None,
        None,
        json!({ "version": "0.7.0" }),
    );
    let pkg_serde = b.add_node(
        "pkg:serde",
        NodeKind::Package,
        "serde",
        None,
        None,
        json!({ "version": "1.0.0" }),
    );
    b.add_edge(p_dom, pkg_axum, RelationshipKind::DependsOn);
    b.add_edge(p_dom, pkg_serde, RelationshipKind::DependsOn);
    b.add_edge(p_inf, pkg_axum, RelationshipKind::DependsOn);

    let store = b.build(&ws, "graph_arch.db");
    let repo = FileGateRepository::new(&ws.root);
    let engine = GateExecutionEngine::with_repository(&store, repo.clone());
    let gate = starter_gate("SIG-R-A-001");

    let res1 = engine.check_gate(&gate);
    assert_eq!(res1.status, GateCheckStatus::FailedNew);
    assert_eq!(res1.violations.len(), 1);
    assert_eq!(res1.violations[0].symbol.as_deref(), Some("domain-models"));
    assert!(
        res1.violations[0]
            .message
            .as_deref()
            .unwrap_or("")
            .contains("axum")
    );

    let baseline = RatchetService::create_updated_baseline(&gate, &res1.violations, None);
    repo.save_baseline(&baseline, &gate).expect("save baseline");

    let res2 = engine.check_gate(&gate);
    assert_eq!(res2.status, GateCheckStatus::PassedTolerated);
    assert!(res2.new_violations.is_empty());
    assert_eq!(res2.tolerated_violations.len(), 1);
}

#[test]
fn gate_sig_r_c_001_detects_async_tokio_blocking_calls() {
    let ws = TempWorkspace::new("sig_r_c_001");
    let mut b = SeedBuilder::new();
    let fn_async = b.add_node(
        "fn:async_handler",
        NodeKind::Function,
        "async_handler",
        Some("src/handler.rs"),
        Some("src/handler.rs"),
        json!({ "is_async": true, "is_test": false, "start_line": 15 }),
    );
    let fn_sync = b.add_node(
        "fn:sync_worker",
        NodeKind::Function,
        "sync_worker",
        Some("src/worker.rs"),
        Some("src/worker.rs"),
        json!({ "is_async": false, "is_test": false, "start_line": 30 }),
    );
    let fn_sleep = b.add_node(
        "fn:sleep",
        NodeKind::Function,
        "std::thread::sleep",
        None,
        None,
        json!({ "full_name": "std::thread::sleep" }),
    );
    let fn_tokio = b.add_node(
        "fn:tokio_sleep",
        NodeKind::Function,
        "tokio::time::sleep",
        None,
        None,
        json!({ "full_name": "tokio::time::sleep" }),
    );
    b.add_edge(fn_async, fn_sleep, RelationshipKind::Calls);
    b.add_edge(fn_async, fn_tokio, RelationshipKind::Calls);
    b.add_edge(fn_sync, fn_sleep, RelationshipKind::Calls);

    let store = b.build(&ws, "graph_tokio.db");
    let repo = FileGateRepository::new(&ws.root);
    let engine = GateExecutionEngine::with_repository(&store, repo.clone());
    let gate = starter_gate("SIG-R-C-001");

    let res1 = engine.check_gate(&gate);
    assert_eq!(res1.status, GateCheckStatus::FailedNew);
    assert_eq!(res1.violations.len(), 1);
    assert_eq!(res1.violations[0].symbol.as_deref(), Some("async_handler"));
    assert!(
        res1.violations[0]
            .message
            .as_deref()
            .unwrap_or("")
            .contains("std::thread::sleep")
    );

    let baseline = RatchetService::create_updated_baseline(&gate, &res1.violations, None);
    repo.save_baseline(&baseline, &gate).expect("save baseline");

    let res2 = engine.check_gate(&gate);
    assert_eq!(res2.status, GateCheckStatus::PassedTolerated);
    assert!(res2.new_violations.is_empty());
    assert_eq!(res2.tolerated_violations.len(), 1);
}

#[test]
fn gate_sig_r_d_001_detects_unparameterized_sql_queries() {
    let ws = TempWorkspace::new("sig_r_d_001");
    let mut b = SeedBuilder::new();
    let fn_vuln = b.add_node(
        "fn:vuln_query",
        NodeKind::Function,
        "vuln_query",
        Some("src/db.rs"),
        Some("src/db.rs"),
        json!({ "start_line": 25 }),
    );
    let fn_safe = b.add_node(
        "fn:safe_query",
        NodeKind::Function,
        "safe_query",
        Some("src/db.rs"),
        Some("src/db.rs"),
        json!({ "start_line": 50 }),
    );
    let q_vuln = b.add_node("q:vuln", NodeKind::Query, "SELECT users", None, None, json!({}));
    let q_safe = b.add_node("q:safe", NodeKind::Query, "SELECT users", None, None, json!({}));
    let lit_bad = b.add_node(
        "lit:bad_sql",
        NodeKind::CallLiteral,
        "bad_sql",
        Some("src/db.rs"),
        Some("src/db.rs"),
        json!({
            "callee": "format!",
            "value": "SELECT * FROM users WHERE id = {}",
            "line": 26
        }),
    );
    let lit_good = b.add_node(
        "lit:good_sql",
        NodeKind::CallLiteral,
        "good_sql",
        Some("src/db.rs"),
        Some("src/db.rs"),
        json!({
            "callee": "sqlx::query",
            "value": "SELECT * FROM users WHERE id = $1",
            "line": 51
        }),
    );
    b.add_edge(fn_vuln, q_vuln, RelationshipKind::QueriesDb);
    b.add_edge(fn_vuln, lit_bad, RelationshipKind::PassesLiteral);
    b.add_edge(fn_safe, q_safe, RelationshipKind::QueriesDb);
    b.add_edge(fn_safe, lit_good, RelationshipKind::PassesLiteral);

    let store = b.build(&ws, "graph_sqli.db");
    let repo = FileGateRepository::new(&ws.root);
    let engine = GateExecutionEngine::with_repository(&store, repo.clone());
    let gate = starter_gate("SIG-R-D-001");

    let res1 = engine.check_gate(&gate);
    assert_eq!(res1.status, GateCheckStatus::FailedNew);
    assert_eq!(res1.violations.len(), 1);
    assert_eq!(res1.violations[0].symbol.as_deref(), Some("vuln_query"));
    assert!(
        res1.violations[0]
            .message
            .as_deref()
            .unwrap_or("")
            .contains("SELECT * FROM users")
    );

    let baseline = RatchetService::create_updated_baseline(&gate, &res1.violations, None);
    repo.save_baseline(&baseline, &gate).expect("save baseline");

    let res2 = engine.check_gate(&gate);
    assert_eq!(res2.status, GateCheckStatus::PassedTolerated);
    assert!(res2.new_violations.is_empty());
    assert_eq!(res2.tolerated_violations.len(), 1);
}

// =========================================================================
// PolynomialComplexityGateTests.cs (1 test)
// =========================================================================

#[test]
fn complexity_metrics_and_gates_catch_linear_scans_and_inter_procedural_quadratic_loops_without_flagging_hashset_or_tree_dfs()
{
    let ws = TempWorkspace::new("poly_gates");
    ws.write(
        "SampleService/SampleService.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
    );
    ws.write(
        "SampleService/OrderProcessor.cs",
        r#"namespace SampleService;

public sealed class TreeNode
{
    public List<TreeNode> Children { get; } = [];
}

public sealed class OrderContext
{
    public List<string> AllFiles { get; } = [];
    public Dictionary<string, string> BindingsLookup { get; } = new();
    public Dictionary<string, List<string>> ItemsByGroup { get; } = new();
}

public sealed class OrderProcessor
{
    private static readonly string[] AllowedSuffixes = [".cs", ".ts", ".go"];

    // BAD 1 (SIG-M-R-003): List.Contains + LINQ FirstOrDefault inside a loop
    public List<string> CollectQuadraticDuplicates(List<string> rawItems, List<string> catalog)
    {
        var seenList = new List<string>();
        foreach (var item in rawItems)
        {
            if (!seenList.Contains(item) && catalog.FirstOrDefault(c => c == item) != null)
            {
                seenList.Add(item);
            }
        }
        return seenList;
    }

    // BAD 2 (SIG-M-R-004): Outer loop -> intermediate helper -> inner loop over unpartitioned AllFiles
    public int ProcessProjectsQuadratically(List<string> projects, OrderContext ctx)
    {
        var count = 0;
        foreach (var proj in projects)
        {
            count += EnrichSingleProject(proj, ctx);
        }
        return count;
    }

    private int EnrichSingleProject(string proj, OrderContext ctx)
    {
        return ScanGlobalFilesForProject(proj, ctx);
    }

    private int ScanGlobalFilesForProject(string proj, OrderContext ctx)
    {
        var matched = 0;
        foreach (var file in ctx.AllFiles)
        {
            if (file.StartsWith(proj)) matched++;
        }
        return matched;
    }

    // GOOD 1: HashSet.Contains + constant-bounded suffix array + partitioned TryGetValue lookup
    public int ProcessCleanLinear(List<string> items, OrderContext ctx)
    {
        var seenSet = new HashSet<string>();
        var total = 0;
        foreach (var item in items)
        {
            if (seenSet.Contains(item)) continue;
            seenSet.Add(item);
            for (var i = 0; i < AllowedSuffixes.Length; i++)
            {
                if (item.EndsWith(AllowedSuffixes[i])) total++;
            }
            if (ctx.ItemsByGroup.TryGetValue(item, out var groupBucket))
            {
                foreach (var member in groupBucket)
                {
                    total += member.Length;
                }
            }
        }
        return total;
    }

    // GOOD 2: Recursive tree DFS must not accumulate infinite caller_loop_depth across self-recursion
    public int CountTreeNodesDfs(TreeNode node)
    {
        var count = 1;
        foreach (var child in node.Children)
        {
            count += CountTreeNodesDfs(child);
        }
        return count;
    }
}
"#,
    );

    let store = ws.scan();

    let scalar_i64 = |q: &str| -> i64 {
        let res = store.execute_cypher(q, &BTreeMap::new()).expect(q);
        res.rows
            .first()
            .and_then(|r| r.first())
            .and_then(Value::as_i64)
            .unwrap_or(0)
    };
    let scalar_bool = |q: &str| -> bool {
        let res = store.execute_cypher(q, &BTreeMap::new()).expect(q);
        res.rows
            .first()
            .and_then(|r| r.first())
            .and_then(|v| match v {
                Value::Bool(b) => Some(*b),
                Value::Number(n) => Some(n.as_i64().unwrap_or(0) != 0),
                _ => None,
            })
            .unwrap_or(false)
    };

    let bad_linear_scans = scalar_i64(
        "MATCH (f:Function {name: 'CollectQuadraticDuplicates'}) RETURN coalesce(f.loop_linear_scan_count, 0)",
    );
    assert!(
        bad_linear_scans >= 2,
        "expected >= 2 linear scans in CollectQuadraticDuplicates, got {bad_linear_scans}"
    );

    let clean_linear_scans = scalar_i64(
        "MATCH (f:Function {name: 'ProcessCleanLinear'}) RETURN coalesce(f.loop_linear_scan_count, 0)",
    );
    assert_eq!(clean_linear_scans, 0);

    let leaf_caller_depth = scalar_i64(
        "MATCH (f:Function {name: 'ScanGlobalFilesForProject'}) RETURN coalesce(f.caller_loop_depth, 0)",
    );
    let leaf_has_unpart = scalar_bool(
        "MATCH (f:Function {name: 'ScanGlobalFilesForProject'}) RETURN coalesce(f.has_unpartitioned_loop, false)",
    );
    assert_eq!(leaf_caller_depth, 1);
    assert!(leaf_has_unpart);

    let dfs_caller_depth = scalar_i64(
        "MATCH (f:Function {name: 'CountTreeNodesDfs'}) RETURN coalesce(f.caller_loop_depth, 0)",
    );
    assert_eq!(
        dfs_caller_depth, 0,
        "Self-recursive tree DFS must not amplify caller_loop_depth"
    );

    let engine = GateExecutionEngine::new(&store, &ws.root);

    let mut r003_gate = starter_gate("SIG-M-R-003");
    r003_gate.ratchet.enabled = false;
    let r003 = engine.check_gate(&r003_gate);
    let r003_syms: Vec<&str> = r003
        .violations
        .iter()
        .filter_map(|v| v.symbol.as_deref())
        .collect();
    assert!(
        r003_syms.contains(&"CollectQuadraticDuplicates"),
        "r003_syms={r003_syms:?}"
    );
    assert!(!r003_syms.contains(&"ProcessCleanLinear"));

    let mut r004_gate = starter_gate("SIG-M-R-004");
    r004_gate.ratchet.enabled = false;
    let r004 = engine.check_gate(&r004_gate);
    assert!(
        r004.violations.iter().any(|v| {
            v.symbol.as_deref().unwrap_or("").contains("EnrichSingleProject")
                && v.target.as_deref().unwrap_or("").contains("ScanGlobalFilesForProject")
        }),
        "r004 violations: {:?}",
        r004.violations
    );
    assert!(
        !r004
            .violations
            .iter()
            .any(|v| v.symbol.as_deref().unwrap_or("").contains("CountTreeNodesDfs"))
    );
}

// =========================================================================
// SecurityAuthzOntologyAndGatesTests.cs (1 test)
// =========================================================================

#[test]
fn authz_ontology_and_security_gates_classifies_sensitivity_tenant_scope_and_detects_violations() {
    let ws = TempWorkspace::new("sec_authz");
    ws.write(
        "SecApi.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk.Web">
  <ItemGroup>
    <PackageReference Include="Microsoft.EntityFrameworkCore" Version="9.0.0" />
  </ItemGroup>
</Project>
"#,
    );
    ws.write(
        "Models.cs",
        r#"using System.ComponentModel.DataAnnotations;
using System.ComponentModel.DataAnnotations.Schema;
using Microsoft.EntityFrameworkCore;

namespace SecApi;

[Table("customers")]
public class Customer
{
    [Key] public int Id { get; set; }
    public string Email { get; set; } = "";
}

[Table("payment_cards")]
public class PaymentCard
{
    [Key] public int Id { get; set; }
    public string CardNumber { get; set; } = "";
}

[Table("api_keys")]
public class ApiKey
{
    [Key] public int Id { get; set; }
    public string SecretHash { get; set; } = "";
}

[Table("audit_events")]
public class AuditEvent
{
    [Key] public int Id { get; set; }
    public string Message { get; set; } = "";
}

[Table("cluster_members")]
public class ClusterMember
{
    [Key] public int Id { get; set; }
    public int UserId { get; set; }
    public string NodeAddress { get; set; } = "";
}

public class AppDbContext : DbContext
{
    public DbSet<Customer> Customers => Set<Customer>();
    public DbSet<PaymentCard> PaymentCards => Set<PaymentCard>();
    public DbSet<ApiKey> ApiKeys => Set<ApiKey>();
    public DbSet<AuditEvent> AuditEvents => Set<AuditEvent>();
    public DbSet<ClusterMember> ClusterMembers => Set<ClusterMember>();
}
"#,
    );
    ws.write(
        "Controllers.cs",
        r#"using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;

namespace SecApi;

public class TenantOwnerGuard
{
    public bool HandleRequirementAsync()
    {
        try
        {
            return true;
        }
        catch (Exception)
        {
        }
        return false;
    }
}

[ApiController]
public class BillingController : ControllerBase
{
    private readonly AppDbContext _db;
    public BillingController(AppDbContext db) => _db = db;

    [HttpGet("/api/public/customers")]
    [AllowAnonymous]
    public object GetPublicCustomers() => _db.Customers.ToList();

    [HttpPost("/api/admin/billing")]
    [Authorize]
    public void UpdateBilling()
    {
        _db.PaymentCards.Add(new PaymentCard());
    }

    [HttpPost("/api/public/audit")]
    [AllowAnonymous]
    public void WritePublicAudit()
    {
        _db.AuditEvents.Add(new AuditEvent());
    }

    [HttpGet("/api/tenant/orders")]
    [Authorize(Policy = "TenantOwnerGuard")]
    public object GetTenantOrders() => _db.Customers.ToList();
}
"#,
    );

    let store = ws.scan();
    let empty = BTreeMap::new();

    // 1. Verify DataSensitivity classification on Table nodes
    let sens_res = store
        .execute_cypher(
            "MATCH (t:Table) RETURN t.name AS name, t.sensitivity AS sensitivity",
            &empty,
        )
        .expect("table sensitivity");
    let mut sensitivities = BTreeMap::new();
    for row in &sens_res.rows {
        let name = row
            .first()
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let sens = row
            .get(1)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        sensitivities.insert(name, sens);
    }
    assert_eq!(sensitivities.get("customers").map(String::as_str), Some("pii"));
    assert_eq!(
        sensitivities.get("payment_cards").map(String::as_str),
        Some("pci")
    );
    assert_eq!(
        sensitivities.get("api_keys").map(String::as_str),
        Some("secret")
    );
    assert!(
        sensitivities
            .get("audit_events")
            .is_none_or(|s| s.is_empty())
    );
    assert!(
        sensitivities
            .get("cluster_members")
            .is_none_or(|s| s.is_empty())
    );

    // 2. Verify SIG-SEC-002 detects anonymous access to PII table (customers)
    let sec002 = store
        .execute_cypher(
            r#"MATCH (ep:Endpoint)-[:EXPOSED_BY|TRIGGERS|IMPLEMENTED_BY]->(fn:Function)
      -[:CALLS*0..4]->(acc:Function)-[:READS_FROM|WRITES_TO]->(tbl:Table)
WHERE tbl.sensitivity IN ['pii', 'pci', 'secret']
  AND NOT coalesce(fn.is_test, false) AND NOT coalesce(acc.is_test, false)
  AND (NOT EXISTS((ep)-[:GUARDED_BY]->(:Policy))
       OR EXISTS((ep)-[:GUARDED_BY]->(:Policy {kind: 'anonymous'})))
RETURN DISTINCT coalesce(ep.route, ep.route_template, '') AS ep, tbl.name AS tbl"#,
            &empty,
        )
        .expect("sec002");
    assert!(
        sec002.rows.iter().any(|r| {
            r.first().and_then(Value::as_str).unwrap_or("").contains("/api/public/customers")
                && r.get(1)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .eq_ignore_ascii_case("customers")
        }),
        "sec002 rows: {:?}",
        sec002.rows
    );
    assert!(
        !sec002
            .rows
            .iter()
            .any(|r| r.first().and_then(Value::as_str).unwrap_or("").contains("/api/tenant/orders"))
    );

    // 3. Verify SIG-SEC-003 detects privileged /api/admin/billing lacking role/permission/custom_guard
    let sec003 = store
        .execute_cypher(
            r#"MATCH (ep:Endpoint)
WHERE (toLower(coalesce(ep.route, ep.route_template, '')) CONTAINS '/admin'
    OR toLower(coalesce(ep.route, ep.route_template, '')) CONTAINS '/billing')
  AND NOT EXISTS((ep)-[:GUARDED_BY]->(:Policy {kind: 'role'}))
  AND NOT EXISTS((ep)-[:GUARDED_BY]->(:Policy {kind: 'permission'}))
  AND NOT EXISTS((ep)-[:GUARDED_BY]->(:Policy {kind: 'custom_guard'}))
RETURN DISTINCT coalesce(ep.route, ep.route_template, '') AS ep"#,
            &empty,
        )
        .expect("sec003");
    assert!(
        sec003
            .rows
            .iter()
            .any(|r| r.first().and_then(Value::as_str).unwrap_or("").contains("/api/admin/billing")),
        "sec003 rows: {:?}",
        sec003.rows
    );

    // 4. Verify SIG-SEC-004 detects explicit anonymous DB write (/api/public/audit -> audit_events)
    let sec004 = store
        .execute_cypher(
            r#"MATCH (ep:Endpoint)-[:GUARDED_BY]->(pol:Policy {kind: 'anonymous'}),
      (ep)-[:EXPOSED_BY|TRIGGERS|IMPLEMENTED_BY]->(fn:Function)-[:CALLS*0..4]->(w:Function)-[:WRITES_TO]->(tbl:Table)
WHERE NOT coalesce(fn.is_test, false) AND NOT coalesce(w.is_test, false)
RETURN DISTINCT coalesce(ep.route, ep.route_template, '') AS ep, tbl.name AS tbl"#,
            &empty,
        )
        .expect("sec004");
    assert!(
        sec004.rows.iter().any(|r| {
            let ep = r.first().and_then(Value::as_str).unwrap_or("");
            let tbl = r.get(1).and_then(Value::as_str).unwrap_or("");
            ep.contains("/api/public/audit")
                && (tbl.eq_ignore_ascii_case("audit_events")
                    || tbl.eq_ignore_ascii_case("AuditEvents"))
        }),
        "sec004 rows: {:?}",
        sec004.rows
    );

    // 5. Verify SIG-SEC-005 detects empty catch inside auth guard enforcing policy
    let sec005 = store
        .execute_cypher(
            r#"MATCH (pol:Policy)-[:ENFORCED_BY]->(fn:Function)-[:DECLARES|CONTAINS*1..4]->(c:Scope)
WHERE toLower(coalesce(c.kind, c.scope_kind, '')) = 'catch' AND coalesce(c.is_empty, false) = true AND NOT coalesce(fn.is_test, false)
RETURN DISTINCT pol.name AS pol, fn.name AS fn"#,
            &empty,
        )
        .expect("sec005");
    assert!(
        sec005.rows.iter().any(|r| {
            r.first().and_then(Value::as_str) == Some("TenantOwnerGuard")
                && r.get(1)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .contains("HandleRequirementAsync")
        }),
        "sec005 rows: {:?}",
        sec005.rows
    );

    // 6. Verify all 5 security starter gates are registered in starter_gate_catalog()
    let cat_ids: Vec<String> = starter_gate_catalog().into_iter().map(|g| g.id).collect();
    for id in [
        "SIG-SEC-001",
        "SIG-SEC-002",
        "SIG-SEC-003",
        "SIG-SEC-004",
        "SIG-SEC-005",
    ] {
        assert!(cat_ids.iter().any(|x| x == id), "missing starter gate {id}");
    }
}

// =========================================================================
// SecurityAndProtocolTests.cs (4 tests)
// =========================================================================

fn create_security_protocol_workspace() -> (TempWorkspace, GraphStore) {
    let ws = TempWorkspace::new("sec_proto");

    ws.write(
        "DotNetApp/DotNetApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"></Project>"#,
    );
    ws.write(
        "DotNetApp/SecureOrdersController.cs",
        r#"using Microsoft.AspNetCore.Mvc;
using Microsoft.AspNetCore.Authorization;

namespace DotNetApp.Controllers;

[ApiController]
[Route("api/[controller]")]
public class SecureOrdersController : ControllerBase
{
    [Authorize(Roles = "Admin,Manager")]
    [HttpPost("admin-refund")]
    public IActionResult RefundOrder() => Ok();

    [AllowAnonymous]
    [HttpGet("public-catalog")]
    public IActionResult GetCatalog() => Ok();
}
"#,
    );

    ws.write("JavaApp/pom.xml", "<project></project>");
    ws.write(
        "JavaApp/UserController.java",
        r#"package com.example.demo;

import org.springframework.web.bind.annotation.*;
import org.springframework.security.access.prepost.PreAuthorize;
import jakarta.annotation.security.RolesAllowed;
import jakarta.annotation.security.PermitAll;

@RestController
@RequestMapping("/api/users")
public class UserController {

    @RolesAllowed("ADMIN")
    @DeleteMapping("/{id}")
    public void deleteUser(@PathVariable String id) {}

    @PermitAll
    @GetMapping("/health")
    public String health() { return "OK"; }
}
"#,
    );

    ws.write(
        "TsApp/package.json",
        r#"{"name":"TsApp","dependencies":{"@nestjs/common":"^10.0.0"}}"#,
    );
    ws.write(
        "TsApp/PaymentsController.ts",
        r#"import { Controller, Get, Post } from '@nestjs/common';

@Controller('payments')
export class PaymentsController {
    @Roles('finance-admin')
    @Post('charge')
    charge() {}

    @Public()
    @Get('plans')
    getPlans() {}
}
"#,
    );

    let store = ws.scan();
    (ws, store)
}

#[test]
fn csharp_security_boundary_extraction() {
    let (_ws, store) = create_security_protocol_workspace();
    let empty = BTreeMap::new();

    let res = store
        .execute_cypher(
            "MATCH (e:Endpoint) WHERE e.name CONTAINS 'admin-refund' RETURN e.name AS name, e.required_roles AS roles, e.protocol AS protocol",
            &empty,
        )
        .expect("csharp roles query");
    assert!(!res.rows.is_empty(), "No endpoint with required_roles found for C# admin-refund");
    let roles = res.rows[0].get(1).and_then(Value::as_str).unwrap_or("");
    assert!(roles.contains("Admin"), "roles={roles:?}");
    let protocol = res.rows[0].get(2).and_then(Value::as_str).unwrap_or("");
    assert_eq!(protocol, "REST");

    let anon = store
        .execute_cypher(
            "MATCH (e:Endpoint {is_anonymous: true}) WHERE e.name CONTAINS 'public-catalog' RETURN e.name AS name",
            &empty,
        )
        .expect("csharp anon query");
    assert!(!anon.rows.is_empty(), "Anonymous endpoint not flagged as is_anonymous: true in C#");
}

#[test]
fn java_security_boundary_extraction() {
    let (_ws, store) = create_security_protocol_workspace();
    let empty = BTreeMap::new();

    // Note: in `ce2`, `EndpointProps` stores the normalized route in `route` (not `route_template`)
    // and names REST endpoints `"{VERB}:{route}"` (e.g. `"DELETE:/api/users/{id}"`).
    // Use `coalesce(e.route_template, e.route, '')` consistent with `ce-storage` / `ce-gates`.
    let res = store
        .execute_cypher(
            "MATCH (e:Endpoint) WHERE e.name CONTAINS 'deleteUser' OR coalesce(e.route_template, e.route, '') CONTAINS '{id}' RETURN e.name AS name, e.required_roles AS roles",
            &empty,
        )
        .expect("java roles query");
    assert!(!res.rows.is_empty(), "No endpoint found in Java controller");
    let roles = res.rows[0].get(1).and_then(Value::as_str).unwrap_or("");
    assert!(roles.contains("ADMIN"), "roles={roles:?}");

    let anon = store
        .execute_cypher(
            "MATCH (e:Endpoint {is_anonymous: true}) WHERE e.name CONTAINS 'health' OR coalesce(e.route_template, e.route, '') CONTAINS 'health' RETURN e.name AS name",
            &empty,
        )
        .expect("java anon query");
    assert!(!anon.rows.is_empty(), "Java PermitAll endpoint not flagged as is_anonymous: true");
}

#[test]
fn typescript_security_boundary_extraction() {
    let (_ws, store) = create_security_protocol_workspace();
    let empty = BTreeMap::new();

    let res = store
        .execute_cypher(
            "MATCH (e:Endpoint) WHERE e.required_roles CONTAINS 'finance-admin' RETURN e.name AS name, e.required_roles AS roles",
            &empty,
        )
        .expect("ts roles query");
    assert!(!res.rows.is_empty(), "No endpoint with required_roles found in NestJS controller");

    let anon = store
        .execute_cypher(
            "MATCH (e:Endpoint {is_anonymous: true}) WHERE e.name CONTAINS 'plans' RETURN e.name AS name",
            &empty,
        )
        .expect("ts anon query");
    assert!(!anon.rows.is_empty(), "NestJS @Public() endpoint not flagged as is_anonymous: true");
}

#[test]
fn security_auditing_cypher_query() {
    let (_ws, store) = create_security_protocol_workspace();
    let empty = BTreeMap::new();

    let res = store
        .execute_cypher(
            "MATCH (e:Endpoint) RETURN e.name AS name, coalesce(e.protocol, 'REST') AS protocol, e.is_anonymous AS isAnonymous, e.required_roles AS roles",
            &empty,
        )
        .expect("audit query");
    assert!(res.rows.len() >= 3, "Expected >= 3 endpoints, got {}", res.rows.len());

    let has_anonymous = res.rows.iter().any(|r| match r.get(2) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    });
    let has_roles = res
        .rows
        .iter()
        .any(|r| r.get(3).and_then(Value::as_str).is_some_and(|s| !s.is_empty()));
    assert!(has_anonymous, "expected anonymous endpoints");
    assert!(has_roles, "expected role-guarded endpoints");
}
