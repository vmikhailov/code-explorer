//! Tier-1 Indexing-backed E2E companion tests for Test Impact Analysis,
//! ported from `CodeExplorer.Tests/TestImpactAnalysisTests.cs` (4 tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::AnalysisService;
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;
use serde_json::Value;

static SEQ: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&DotnetPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new_tia(tag: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_tia_e2e_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(root.join("OrderService")).expect("create OrderService dir");
        std::fs::create_dir_all(root.join("OrderService.Tests"))
            .expect("create OrderService.Tests dir");

        std::fs::write(
            root.join("OrderService/OrderService.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
</Project>
"#,
        )
        .expect("write OrderService.csproj");

        std::fs::write(
            root.join("OrderService/OrderProcessor.cs"),
            r#"namespace OrderService;

public class OrderProcessor
{
    public void ProcessPayment()
    {
        System.Console.WriteLine("Processing...");
    }
}
"#,
        )
        .expect("write OrderProcessor.cs");

        std::fs::write(
            root.join("OrderService.Tests/OrderService.Tests.csproj"),
            r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
  </PropertyGroup>
  <ItemGroup>
    <PackageReference Include="xunit" Version="2.9.0" />
    <PackageReference Include="Microsoft.NET.Test.Sdk" Version="17.11.0" />
  </ItemGroup>
  <ItemGroup>
    <ProjectReference Include="..\OrderService\OrderService.csproj" />
  </ItemGroup>
</Project>
"#,
        )
        .expect("write OrderService.Tests.csproj");

        std::fs::write(
            root.join("OrderService.Tests/OrderProcessorTests.cs"),
            r#"namespace OrderService.Tests;

using OrderService;
using Xunit;

public class OrderProcessorTests
{
    [Fact]
    public void Test_ProcessPayment_Success()
    {
        var proc = new OrderProcessor();
        proc.ProcessPayment();
    }
}
"#,
        )
        .expect("write OrderProcessorTests.cs");

        let db = root.join(".ce").join("graph.db");
        std::fs::create_dir_all(db.parent().unwrap()).expect("create .ce dir");
        let env = &*ENV;
        let mut opts = IndexOptions::new(&root, &db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .expect("scan TIA workspace");

        Self { root, db }
    }

    fn store(&self) -> GraphStore {
        GraphStore::open_read_only(&self.db).expect("open graph.db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn e2e_test_suite_node_is_materialized_and_has_tests_relationship() {
    let ws = TempWorkspace::new_tia("suite");
    let store = ws.store();
    let empty = BTreeMap::new();

    let ts_res = store
        .execute_cypher(
            "MATCH (ts:TestSuite) RETURN ts.name AS name, ts.kind AS kind",
            &empty,
        )
        .expect("query TestSuite");
    assert!(!ts_res.rows.is_empty(), "No TestSuite node materialized");
    let suite_name = ts_res.rows[0][0].as_str().unwrap_or("");
    assert!(
        suite_name.eq_ignore_ascii_case("OrderService.Tests"),
        "suite_name={suite_name}"
    );

    let tests_rel = store
        .execute_cypher(
            "MATCH (ts:TestSuite)-[r:TESTS]->(target) RETURN ts.name AS suite, target.name AS target",
            &empty,
        )
        .expect("query TESTS edge");
    assert!(
        !tests_rel.rows.is_empty(),
        "TestSuite does not have a TESTS relationship"
    );
}

#[test]
fn e2e_function_node_is_tagged_as_test() {
    let ws = TempWorkspace::new_tia("fn_tag");
    let store = ws.store();

    let res = store
        .execute_cypher(
            "MATCH (f:Function) WHERE f.name = 'Test_ProcessPayment_Success' RETURN f.name AS name, f.is_test AS isTest, f.test_framework AS framework",
            &BTreeMap::new(),
        )
        .expect("query test function");
    assert_eq!(
        res.rows.len(),
        1,
        "Expected 1 Test_ProcessPayment_Success node, got {:?}",
        res.rows
    );
    let is_test = match res.rows[0].get(1) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => false,
    };
    assert!(is_test, "expected is_test=true, got {:?}", res.rows[0]);
    assert_eq!(res.rows[0].get(2).and_then(Value::as_str), Some("xunit"));
}

#[test]
fn e2e_get_affected_tests_traces_changed_source_file_to_test() {
    let ws = TempWorkspace::new_tia("src_change");
    let store = ws.store();
    let svc = AnalysisService::new(&store);

    let report = svc
        .affected_tests(&["OrderService/OrderProcessor.cs"], &[], 5)
        .expect("affected_tests");
    let names: Vec<&str> = report
        .affected_tests
        .iter()
        .map(|t| t.test_name.as_str())
        .collect();
    assert!(
        names.contains(&"Test_ProcessPayment_Success"),
        "Expected Test_ProcessPayment_Success for OrderProcessor.cs, got {names:?}"
    );
}

#[test]
fn e2e_get_affected_tests_traces_changed_test_file_to_self() {
    let ws = TempWorkspace::new_tia("test_change");
    let store = ws.store();
    let svc = AnalysisService::new(&store);

    let report = svc
        .affected_tests(&["OrderService.Tests/OrderProcessorTests.cs"], &[], 5)
        .expect("affected_tests");
    let names: Vec<&str> = report
        .affected_tests
        .iter()
        .map(|t| t.test_name.as_str())
        .collect();
    assert!(
        names.contains(&"Test_ProcessPayment_Success"),
        "Expected Test_ProcessPayment_Success for OrderProcessorTests.cs, got {names:?}"
    );
}
