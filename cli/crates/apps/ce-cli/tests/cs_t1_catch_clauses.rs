//! Ported from `CatchClauseExtractionTests.cs` (all 9 methods).
//!
//! Tests TypeScript & C# empty catch detection, comment awareness, spec-file exclusion,
//! scope tree extraction (try/catch/finally/loop/branch/resource), function complexity &
//! loop-await metrics, starter scope gates, and `ScanIssue` recording for syntax errors.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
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
            "ce2_t1_catch_{tag}_{}_{}",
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

fn bool_cell(val: &serde_json::Value) -> bool {
    match val {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        serde_json::Value::String(s) => matches!(s.as_str(), "true" | "1"),
        _ => false,
    }
}

fn i64_cell(val: &serde_json::Value) -> i64 {
    match val {
        serde_json::Value::Number(n) => n.as_i64().unwrap_or(0),
        serde_json::Value::String(s) => s.parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

#[test]
fn typescript_empty_catch_is_flagged_as_empty_and_no_comment() {
    let ws = TempWorkspace::new("ts_empty_catch");
    ws.write("package.json", r#"{"name": "catch-ts"}"#);
    ws.write(
        "sample.service.ts",
        r#"
export class Worker {
    run() {
        try {
            doSomething();
        } catch (e) {
        }
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (s:Scope) WHERE s.kind = 'catch' RETURN s.kind, s.is_empty, s.has_comment, s.statement_count",
    );
    assert_eq!(rows.len(), 1, "expected 1 catch Scope; got {rows:?}");
    assert_eq!(str_cell(&rows[0][0]), "catch");
    assert!(bool_cell(&rows[0][1]), "expected is_empty=true; got {:?}", rows[0]);
    assert!(!bool_cell(&rows[0][2]), "expected has_comment=false; got {:?}", rows[0]);
    assert_eq!(i64_cell(&rows[0][3]), 0, "expected statement_count=0; got {:?}", rows[0]);
}

#[test]
fn typescript_empty_catch_with_comment_has_comment_is_true() {
    let ws = TempWorkspace::new("ts_comment_catch");
    ws.write("package.json", r#"{"name": "catch-ts"}"#);
    ws.write(
        "sample.service.ts",
        r#"
export class Worker {
    run() {
        try {
            doSomething();
        } catch (e) {
            // ignored: expected fallback
        }
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (s:Scope) WHERE s.kind = 'catch' RETURN s.is_empty, s.has_comment",
    );
    assert_eq!(rows.len(), 1, "expected 1 catch Scope; got {rows:?}");
    assert!(bool_cell(&rows[0][0]), "expected is_empty=true; got {:?}", rows[0]);
    assert!(bool_cell(&rows[0][1]), "expected has_comment=true; got {:?}", rows[0]);
}

#[test]
fn typescript_non_empty_catch_is_empty_is_false() {
    let ws = TempWorkspace::new("ts_nonempty_catch");
    ws.write("package.json", r#"{"name": "catch-ts"}"#);
    ws.write(
        "sample.service.ts",
        r#"
export class Worker {
    run() {
        try {
            doSomething();
        } catch (e) {
            console.error(e);
        }
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (s:Scope) WHERE s.kind = 'catch' RETURN s.is_empty, s.statement_count",
    );
    assert_eq!(rows.len(), 1, "expected 1 catch Scope; got {rows:?}");
    assert!(!bool_cell(&rows[0][0]), "expected is_empty=false; got {:?}", rows[0]);
    assert!(
        i64_cell(&rows[0][1]) > 0,
        "expected statement_count > 0; got {:?}",
        rows[0]
    );
}

#[test]
fn typescript_spec_file_does_not_produce_catch_clauses() {
    let ws = TempWorkspace::new("ts_spec_catch");
    ws.write("package.json", r#"{"name": "catch-ts"}"#);
    ws.write(
        "worker.service.spec.ts",
        r#"
describe('Worker', () => {
    it('catches error', () => {
        try {
            doSomething();
        } catch (e) {
        }
    });
});
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (s:Scope) WHERE s.kind = 'catch' RETURN s.kind",
    );
    assert!(rows.is_empty(), "spec file must not produce catch scopes; got {rows:?}");
}

#[test]
fn csharp_empty_catch_is_flagged_as_empty_and_no_comment() {
    let ws = TempWorkspace::new("cs_empty_catch");
    ws.write(
        "CatchApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "SampleService.cs",
        r#"
using System;
public class Worker
{
    public void Run()
    {
        try
        {
            DoSomething();
        }
        catch (Exception ex)
        {
        }
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (s:Scope) WHERE s.kind = 'catch' RETURN s.kind, coalesce(s.target_type, s.exception_type, s.name), s.is_empty, s.has_comment, s.statement_count",
    );
    assert_eq!(rows.len(), 1, "expected 1 catch Scope; got {rows:?}");
    assert_eq!(str_cell(&rows[0][0]), "catch");
    assert!(
        str_cell(&rows[0][1]).contains("Exception"),
        "expected catch target_type/exception_type to contain Exception; got {:?}",
        rows[0]
    );
    assert!(bool_cell(&rows[0][2]), "expected is_empty=true; got {:?}", rows[0]);
    assert!(!bool_cell(&rows[0][3]), "expected has_comment=false; got {:?}", rows[0]);
    assert_eq!(i64_cell(&rows[0][4]), 0, "expected statement_count=0; got {:?}", rows[0]);
}

#[test]
fn csharp_empty_catch_with_comment_has_comment_is_true() {
    let ws = TempWorkspace::new("cs_comment_catch");
    ws.write(
        "CatchApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "SampleService.cs",
        r#"
using System;
public class Worker
{
    public void Run()
    {
        try
        {
            DoSomething();
        }
        catch (Exception)
        {
            /* ignored: transient network spike */
        }
    }
}
"#,
    );

    let store = ws.scan();
    let rows = query_rows(
        &store,
        "MATCH (s:Scope) WHERE s.kind = 'catch' RETURN s.is_empty, s.has_comment",
    );
    assert_eq!(rows.len(), 1, "expected 1 catch Scope; got {rows:?}");
    assert!(bool_cell(&rows[0][0]), "expected is_empty=true; got {:?}", rows[0]);
    assert!(bool_cell(&rows[0][1]), "expected has_comment=true; got {:?}", rows[0]);
}

#[test]
fn csharp_scope_tree_extracts_try_catch_finally_loop_resource_and_computes_complexity_and_async_loop_cost() {
    let ws = TempWorkspace::new("cs_scope_tree");
    ws.write(
        "OrderBatch.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "OrderBatchProcessor.cs",
        r#"
using System;
using System.Threading.Tasks;

public class OrderBatchProcessor
{
    public async Task ProcessOrdersAsync(string[] orderIds)
    {
        using (var conn = OpenConnection())
        {
            foreach (var id in orderIds)
            {
                try
                {
                    if (id.Length > 0)
                    {
                        await SaveOrderAsync(id);
                        await AuditOrderAsync(id);
                    }
                }
                catch (InvalidOperationException ex)
                {
                    LogError(ex);
                }
                finally
                {
                    CleanupItem(id);
                }
            }
        }
    }
}
"#,
    );

    let store = ws.scan();
    let fn_rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'ProcessOrdersAsync'}) RETURN f.max_loop_depth, f.loop_await_count, f.cyclomatic_complexity, f.cognitive_complexity, f.max_nesting_depth",
    );
    assert_eq!(fn_rows.len(), 1, "expected single ProcessOrdersAsync function; got {fn_rows:?}");
    assert_eq!(i64_cell(&fn_rows[0][0]), 1, "max_loop_depth should be 1; got {:?}", fn_rows[0]);
    assert_eq!(i64_cell(&fn_rows[0][1]), 2, "loop_await_count should be 2; got {:?}", fn_rows[0]);
    assert!(
        i64_cell(&fn_rows[0][2]) >= 4,
        "cyclomatic_complexity should be >= 4; got {:?}",
        fn_rows[0]
    );
    assert!(
        i64_cell(&fn_rows[0][3]) >= 6,
        "cognitive_complexity should be >= 6; got {:?}",
        fn_rows[0]
    );
    assert!(
        i64_cell(&fn_rows[0][4]) >= 4,
        "max_nesting_depth should be >= 4; got {:?}",
        fn_rows[0]
    );

    let scopes = query_rows(
        &store,
        "MATCH (s:Scope) RETURN s.kind, s.loop_depth, s.await_count, coalesce(s.target_type, s.exception_type, s.name)",
    );
    assert!(
        scopes.iter().any(|r| matches!(str_cell(&r[0]).as_str(), "using" | "resource")),
        "expected resource/using scope; got {scopes:?}"
    );
    assert!(
        scopes.iter().any(|r| str_cell(&r[0]) == "loop" && i64_cell(&r[1]) == 1),
        "expected loop scope with loop_depth == 1; got {scopes:?}"
    );
    assert!(
        scopes.iter().any(|r| str_cell(&r[0]) == "try" && i64_cell(&r[1]) == 1),
        "expected try scope with loop_depth == 1; got {scopes:?}"
    );
    assert!(
        scopes.iter().any(|r| matches!(str_cell(&r[0]).as_str(), "conditional" | "branch") && i64_cell(&r[1]) == 1 && i64_cell(&r[2]) == 2),
        "expected branch scope with loop_depth == 1 and await_count == 2; got {scopes:?}"
    );
    assert!(
        scopes.iter().any(|r| str_cell(&r[0]) == "catch" && str_cell(&r[3]).contains("InvalidOperationException")),
        "expected catch scope for InvalidOperationException; got {scopes:?}"
    );
    assert!(
        scopes.iter().any(|r| str_cell(&r[0]) == "finally"),
        "expected finally scope; got {scopes:?}"
    );
}

#[test]
fn scope_starter_gates_evaluate_async_in_loop_cognitive_complexity_and_resource_in_loop_on_indexed_workspace() {
    let ws = TempWorkspace::new("scope_starter_gates");
    ws.write(
        "Billing.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "OrderSyncService.cs",
        r#"
using System;
using System.IO;
using System.Threading.Tasks;

public class OrderSyncService
{
    public async Task SyncAllOrdersAsync(string[] orderIds)
    {
        foreach (var orderId in orderIds)
        {
            using (var stream = new MemoryStream())
            {
                if (orderId.Length > 0)
                {
                    await FetchOrderAsync(orderId);
                    await SaveOrderAsync(orderId);
                }
            }
        }
    }

    private Task FetchOrderAsync(string id) => Task.CompletedTask;
    private Task SaveOrderAsync(string id) => Task.CompletedTask;
}
"#,
    );

    let store = ws.scan();
    let async_loop_res = query_rows(
        &store,
        "MATCH (fn:Function)-[:DECLARES|CONTAINS*1..6]->(s:Scope) WHERE NOT coalesce(fn.is_test, false) AND s.loop_depth > 0 AND s.await_count > 0 RETURN fn.name, fn.loop_await_count, s.kind, s.loop_depth, s.await_count",
    );
    assert_eq!(
        async_loop_res.len(),
        1,
        "expected single async-in-loop scope match; got {async_loop_res:?}"
    );
    assert_eq!(str_cell(&async_loop_res[0][0]), "SyncAllOrdersAsync");
    assert_eq!(i64_cell(&async_loop_res[0][1]), 2);
    assert_eq!(i64_cell(&async_loop_res[0][3]), 1);
    assert_eq!(i64_cell(&async_loop_res[0][4]), 2);

    let res_in_loop = query_rows(
        &store,
        "MATCH (fn:Function)-[:DECLARES|CONTAINS*1..6]->(s:Scope) WHERE NOT coalesce(fn.is_test, false) AND s.kind IN ['resource', 'using'] AND s.loop_depth > 0 RETURN fn.name, s.kind, coalesce(s.target_type, s.name), s.loop_depth",
    );
    assert_eq!(
        res_in_loop.len(),
        1,
        "expected single resource-in-loop scope match; got {res_in_loop:?}"
    );
    assert_eq!(str_cell(&res_in_loop[0][0]), "SyncAllOrdersAsync");
    assert_eq!(str_cell(&res_in_loop[0][2]), "MemoryStream");
    assert_eq!(i64_cell(&res_in_loop[0][3]), 1);
}

#[test]
fn syntax_error_in_source_file_records_scan_issue_node_and_attaches_to_file_node() {
    let ws = TempWorkspace::new("scan_issue");
    ws.write("package.json", r#"{"name": "test-pkg"}"#);
    ws.write(
        "broken.service.ts",
        "export class BrokenService { public run( { const x = ; } }",
    );

    let store = ws.scan();
    let issues = query_rows(
        &store,
        "MATCH (f:File)-[:CONTAINS]->(i:ScanIssue) RETURN f.path, i.code, i.message, coalesce(i.path, '')",
    );
    assert!(
        !issues.is_empty(),
        "expected ScanIssue node attached to File for syntax error in broken.service.ts; got {issues:?}"
    );
    assert!(
        issues.iter().any(|r| str_cell(&r[0]).ends_with("broken.service.ts")
            || str_cell(&r[3]).ends_with("broken.service.ts")),
        "expected ScanIssue for broken.service.ts; got {issues:?}"
    );
}
