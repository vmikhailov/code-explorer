#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::{
    AffectedTestEntry, AffectedTestGroup, AnalysisService, build_runner_commands_from_groups,
    format_coverage_markdown, format_impact_markdown, parse_diff_hunks,
};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDb {
    path: PathBuf,
    store: Option<GraphStore>,
}

impl TempDb {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ce_analysis_t1_{label}_{}_{}.db",
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_file(&path);
        let store = GraphStore::open(&path).expect("open temp GraphStore");
        Self {
            path,
            store: Some(store),
        }
    }

    fn store(&self) -> &GraphStore {
        self.store.as_ref().expect("temp GraphStore open")
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        self.store.take();
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_extension("db-wal"));
        let _ = std::fs::remove_file(self.path.with_extension("db-shm"));
    }
}

fn seed_order_service_tia_graph(store: &GraphStore) {
    let proj = NodeKind::Project.id();
    let ts = NodeKind::TestSuite.id();
    let file = NodeKind::File.id();
    let typ = NodeKind::Type.id();
    let fun = NodeKind::Function.id();

    let contains = RelationshipKind::Contains.id();
    let depends_on = RelationshipKind::DependsOn.id();
    let tests_rel = RelationshipKind::Tests.id();
    let has_method = RelationshipKind::HasMethod.id();
    let declared_in = RelationshipKind::DeclaredIn.id();
    let calls = RelationshipKind::Calls.id();

    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'proj:order_svc', {proj}, 'OrderService', 'OrderService', 'OrderService', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
               (2, 'ts:order_tests', {ts}, 'OrderService.Tests', 'OrderService.Tests', 'OrderService.Tests', jsonb('{{\"kind\":\"TestSuite\",\"role\":\"Test\",\"test_framework\":\"xunit\"}}')),
               (3, 'file:proc', {file}, 'OrderProcessor.cs', 'OrderService/OrderProcessor.cs', 'OrderService/OrderProcessor.cs', jsonb('{{}}')),
               (4, 'file:proc_tests', {file}, 'OrderProcessorTests.cs', 'OrderService.Tests/OrderProcessorTests.cs', 'OrderService.Tests/OrderProcessorTests.cs', jsonb('{{\"is_test\":true}}')),
               (5, 'type:proc', {typ}, 'OrderProcessor', 'OrderService/OrderProcessor.cs', 'OrderService/OrderProcessor.cs', jsonb('{{\"kind\":\"Class\",\"project\":\"OrderService\"}}')),
               (6, 'fn:process_payment', {fun}, 'ProcessPayment', 'OrderService/OrderProcessor.cs', 'OrderService/OrderProcessor.cs', jsonb('{{\"project\":\"OrderService\",\"start_line\":5,\"end_line\":10}}')),
               (7, 'type:proc_tests', {typ}, 'OrderProcessorTests', 'OrderService.Tests/OrderProcessorTests.cs', 'OrderService.Tests/OrderProcessorTests.cs', jsonb('{{\"kind\":\"Class\",\"project\":\"OrderService.Tests\",\"is_test\":true}}')),
               (8, 'fn:test_process_payment', {fun}, 'Test_ProcessPayment_Success', 'OrderService.Tests/OrderProcessorTests.cs', 'OrderService.Tests/OrderProcessorTests.cs', jsonb('{{\"project\":\"OrderService.Tests\",\"is_test\":true,\"test_framework\":\"xunit\",\"symbol\":\"OrderService.Tests.OrderProcessorTests.Test_ProcessPayment_Success\",\"start_line\":12,\"end_line\":18}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (2, 1, {depends_on}, jsonb('{{}}')),
               (2, 1, {tests_rel}, jsonb('{{}}')),
               (1, 3, {contains}, jsonb('{{}}')),
               (2, 4, {contains}, jsonb('{{}}')),
               (5, 6, {has_method}, jsonb('{{}}')),
               (6, 3, {declared_in}, jsonb('{{}}')),
               (7, 8, {has_method}, jsonb('{{}}')),
               (8, 4, {declared_in}, jsonb('{{}}')),
               (8, 6, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed TIA graph");
}

// =========================================================================
// TestImpactAnalysisTests.cs (4 tests on seeded GraphStore)
// =========================================================================

#[test]
fn test_suite_node_is_materialized_and_has_tests_relationship() {
    let db = TempDb::new("tia_suite");
    seed_order_service_tia_graph(db.store());

    let res = db
        .store()
        .execute_cypher(
            "MATCH (ts:TestSuite) RETURN ts.name AS name, ts.kind AS kind",
            &BTreeMap::new(),
        )
        .expect("query TestSuite");
    assert!(!res.rows.is_empty(), "No TestSuite node materialized!");
    let suite_name = res.rows[0][0].as_str().unwrap_or("");
    assert!(
        suite_name.to_ascii_lowercase().contains("orderservice.tests"),
        "expected OrderService.Tests, got {suite_name}"
    );

    let tests_rel = db
        .store()
        .execute_cypher(
            "MATCH (ts:TestSuite)-[r:TESTS]->(target) RETURN ts.name AS suite, target.name AS target",
            &BTreeMap::new(),
        )
        .expect("query TESTS relationship");
    assert!(
        !tests_rel.rows.is_empty(),
        "TestSuite does not have a TESTS relationship!"
    );
}

#[test]
fn function_node_is_tagged_as_test() {
    let db = TempDb::new("tia_fn_tag");
    seed_order_service_tia_graph(db.store());

    let res = db
        .store()
        .execute_cypher(
            "MATCH (f:Function) WHERE f.name = 'Test_ProcessPayment_Success' \
             RETURN f.name AS name, f.is_test AS isTest, f.test_framework AS framework",
            &BTreeMap::new(),
        )
        .expect("query test function");
    assert_eq!(res.rows.len(), 1);
    let is_test_val = &res.rows[0][1];
    assert!(
        is_test_val.as_bool() == Some(true)
            || is_test_val.as_i64() == Some(1)
            || is_test_val.as_str().is_some_and(|s| s.eq_ignore_ascii_case("true")),
        "expected truthy is_test, got {is_test_val:?}"
    );
    assert_eq!(res.rows[0][2].as_str(), Some("xunit"));
}

#[test]
fn get_affected_tests_traces_changed_source_file_to_test() {
    let db = TempDb::new("tia_src");
    seed_order_service_tia_graph(db.store());
    let svc = AnalysisService::new(db.store());

    let report = svc
        .affected_tests(&["OrderProcessor.cs"], &[], 6)
        .expect("affected_tests");
    assert!(
        report.affected_tests_count > 0,
        "Expected at least 1 affected test for OrderProcessor.cs"
    );
    let names: Vec<&str> = report
        .affected_tests
        .iter()
        .map(|t| t.test_name.as_str())
        .collect();
    assert!(
        names.contains(&"Test_ProcessPayment_Success"),
        "expected Test_ProcessPayment_Success in {names:?}"
    );
}

#[test]
fn get_affected_tests_traces_changed_test_file_to_self() {
    let db = TempDb::new("tia_self");
    seed_order_service_tia_graph(db.store());
    let svc = AnalysisService::new(db.store());

    let report = svc
        .affected_tests(&["OrderProcessorTests.cs"], &[], 6)
        .expect("affected_tests");
    assert!(
        report.affected_tests_count > 0,
        "Expected at least 1 affected test for OrderProcessorTests.cs"
    );
    let names: Vec<&str> = report
        .affected_tests
        .iter()
        .map(|t| t.test_name.as_str())
        .collect();
    assert!(
        names.contains(&"Test_ProcessPayment_Success"),
        "expected Test_ProcessPayment_Success in {names:?}"
    );
}

// =========================================================================
// TestIntelligenceServiceTests.cs (10 tests)
// =========================================================================

#[test]
fn git_diff_helper_parse_diff_hunks_extracts_line_ranges_correctly() {
    let sample_diff = "\
diff --git a/src/Core/UserService.cs b/src/Core/UserService.cs
index 1234567..89abcdef 100644
--- a/src/Core/UserService.cs
+++ b/src/Core/UserService.cs
@@ -45,6 +45,8 @@ public void CreateUser()
 {
+    ValidateUser();
+    CheckPermissions();
     Save();
 }
@@ -120,4 +122,5 @@ public void DeleteUser()
 {
+    LogAudit();
     Remove();
 }";

    let hunks = parse_diff_hunks(sample_diff);

    assert_eq!(hunks.len(), 2);
    assert_eq!(hunks[0].file, "src/Core/UserService.cs");
    assert_eq!(hunks[0].start_line, 45);
    assert_eq!(hunks[0].end_line, 52);

    assert_eq!(hunks[1].file, "src/Core/UserService.cs");
    assert_eq!(hunks[1].start_line, 122);
    assert_eq!(hunks[1].end_line, 126);
}

#[test]
fn analyze_coverage_computes_covered_and_uncovered_classes_and_methods() {
    let db = TempDb::new("cov_classes");
    let proj = NodeKind::Project.id();
    let typ = NodeKind::Type.id();
    let fun = NodeKind::Function.id();
    let has_method = RelationshipKind::HasMethod.id();
    let calls = RelationshipKind::Calls.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'proj:core', {proj}, 'CoreLib', 'src/CoreLib', 'src/CoreLib', jsonb('{{\"role\":\"Service\",\"is_library\":\"true\"}}')),
               (2, 'proj:tests', {proj}, 'CoreTests', 'tests/CoreTests', 'tests/CoreTests', jsonb('{{\"role\":\"Test\",\"is_library\":\"false\"}}')),
               (3, 'type:user_svc', {typ}, 'UserService', 'src/CoreLib/UserService.cs', 'src/CoreLib/UserService.cs', jsonb('{{\"kind\":\"Class\",\"project\":\"CoreLib\",\"start_line\":10,\"end_line\":100}}')),
               (4, 'type:order_svc', {typ}, 'OrderService', 'src/CoreLib/OrderService.cs', 'src/CoreLib/OrderService.cs', jsonb('{{\"kind\":\"Class\",\"project\":\"CoreLib\",\"start_line\":10,\"end_line\":80}}')),
               (5, 'fn:user_create', {fun}, 'CreateUser', 'src/CoreLib/UserService.cs', 'src/CoreLib/UserService.cs', jsonb('{{\"project\":\"CoreLib\",\"start_line\":15,\"end_line\":30}}')),
               (6, 'fn:user_delete', {fun}, 'DeleteUser', 'src/CoreLib/UserService.cs', 'src/CoreLib/UserService.cs', jsonb('{{\"project\":\"CoreLib\",\"start_line\":40,\"end_line\":50}}')),
               (7, 'fn:order_place', {fun}, 'PlaceOrder', 'src/CoreLib/OrderService.cs', 'src/CoreLib/OrderService.cs', jsonb('{{\"project\":\"CoreLib\",\"start_line\":15,\"end_line\":40}}')),
               (8, 'fn:test_user_create', {fun}, 'Test_CreateUser_Success', 'tests/CoreTests/UserServiceTests.cs', 'tests/CoreTests/UserServiceTests.cs', jsonb('{{\"project\":\"CoreTests\",\"is_test\":\"true\",\"test_framework\":\"nunit\",\"start_line\":20,\"end_line\":35}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (3, 5, {has_method}, jsonb('{{}}')),
               (3, 6, {has_method}, jsonb('{{}}')),
               (4, 7, {has_method}, jsonb('{{}}')),
               (8, 5, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed coverage graph");

    let svc = AnalysisService::new(db.store());
    let report = svc
        .static_test_coverage(None, None, None, 200)
        .expect("static_test_coverage");

    assert_eq!(report.total_classes, 2);
    assert_eq!(report.covered_classes_count, 1);
    assert_eq!(report.uncovered_classes_count, 1);
    assert_eq!(report.class_coverage_percentage, 50.0);

    assert_eq!(report.total_methods, 3);
    assert_eq!(report.covered_methods_count, 1);
    assert_eq!(report.uncovered_methods_count, 2);
    assert_eq!((report.method_coverage_percentage * 10.0).round() / 10.0, 33.3);

    assert_eq!(report.covered_classes.len(), 1);
    assert_eq!(report.covered_classes[0].name, "UserService");
    assert_eq!(report.covered_classes[0].covered_methods_count, 1);

    assert_eq!(report.uncovered_classes.len(), 1);
    assert_eq!(report.uncovered_classes[0].name, "OrderService");
    assert_eq!(report.uncovered_classes[0].method_count, 1);
}

#[test]
fn analyze_impact_traces_transitive_reverse_calls_to_exact_test_methods() {
    let db = TempDb::new("impact_trans");
    let fun = NodeKind::Function.id();
    let calls = RelationshipKind::Calls.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'fn:repo_save', {fun}, 'SaveEntity', 'src/Repo/DataRepo.cs', 'src/Repo/DataRepo.cs', jsonb('{{\"project\":\"DataRepo\",\"start_line\":10,\"end_line\":25}}')),
               (2, 'fn:svc_process', {fun}, 'ProcessOrder', 'src/Core/OrderService.cs', 'src/Core/OrderService.cs', jsonb('{{\"project\":\"OrderService\",\"start_line\":30,\"end_line\":50}}')),
               (3, 'fn:test_order_process', {fun}, 'Test_ProcessOrder_EmitsEvent', 'tests/OrderServiceTests.cs', 'tests/OrderServiceTests.cs', jsonb('{{\"project\":\"OrderTests\",\"is_test\":\"true\",\"test_framework\":\"nunit\",\"start_line\":15,\"end_line\":35}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (2, 1, {calls}, jsonb('{{}}')),
               (3, 2, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed transitive graph");

    let svc = AnalysisService::new(db.store());

    // 1. Symbol-based TIA
    let report_repo = svc
        .affected_tests(&[], &["SaveEntity"], 6)
        .expect("affected_tests SaveEntity");
    assert_eq!(report_repo.affected_tests.len(), 1);
    let test = &report_repo.affected_tests[0];
    assert_eq!(test.test_name, "Test_ProcessOrder_EmitsEvent");
    assert_eq!(test.depth, 2);
    assert_eq!(test.affected_target, "SaveEntity");
    assert_eq!(test.framework, "nunit");
    assert!(report_repo.runner_commands.contains_key("dotnet"));
    assert!(
        report_repo.runner_commands["dotnet"].contains("OrderServiceTests"),
        "expected OrderServiceTests in {}",
        report_repo.runner_commands["dotnet"]
    );

    // 2. File-based TIA
    let report_file = svc
        .affected_tests(&["src/Core/OrderService.cs"], &[], 6)
        .expect("affected_tests OrderService.cs");
    assert_eq!(report_file.affected_tests.len(), 1);
    assert_eq!(
        report_file.affected_tests[0].test_name,
        "Test_ProcessOrder_EmitsEvent"
    );
    assert_eq!(report_file.affected_tests[0].depth, 1);
}

#[test]
fn formatters_render_markdown_cleanly() {
    let db = TempDb::new("fmt_md");
    let fun = NodeKind::Function.id();
    let calls = RelationshipKind::Calls.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'fn:target', {fun}, 'ExecuteAction', 'src/Target.cs', 'src/Target.cs', jsonb('{{\"project\":\"App\",\"start_line\":5,\"end_line\":15}}')),
               (2, 'fn:test_target', {fun}, 'Test_ExecuteAction_Ok', 'tests/TargetTests.cs', 'tests/TargetTests.cs', jsonb('{{\"project\":\"Tests\",\"is_test\":\"true\",\"test_framework\":\"xunit\",\"start_line\":10,\"end_line\":20}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (2, 1, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed formatter graph");

    let svc = AnalysisService::new(db.store());
    let impact_report = svc
        .affected_tests(&[], &["ExecuteAction"], 6)
        .expect("affected_tests");
    let md_impact = format_impact_markdown(&impact_report);
    assert!(md_impact.contains("Test Impact Analysis"));
    assert!(md_impact.contains("Test_ExecuteAction_Ok"));
    assert!(md_impact.contains("dotnet test"));

    let cov_report = svc
        .static_test_coverage(None, None, None, 200)
        .expect("coverage");
    let md_cov = format_coverage_markdown(&cov_report);
    assert!(md_cov.contains("Test Coverage Report"));
}

#[test]
fn analyze_coverage_filters_by_project_and_status() {
    let db = TempDb::new("cov_filter");
    let proj = NodeKind::Project.id();
    let typ = NodeKind::Type.id();
    let fun = NodeKind::Function.id();
    let has_method = RelationshipKind::HasMethod.id();
    let calls = RelationshipKind::Calls.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'proj:p1', {proj}, 'P1', '', '', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
               (2, 'proj:p2', {proj}, 'P2', '', '', jsonb('{{\"role\":\"Service\",\"is_library\":\"false\"}}')),
               (3, 'type:t1', {typ}, 'Class1', 'src/P1/C1.cs', 'src/P1/C1.cs', jsonb('{{\"project\":\"P1\",\"kind\":\"Class\",\"start_line\":1,\"end_line\":50}}')),
               (4, 'type:t2', {typ}, 'Class2', 'src/P2/C2.cs', 'src/P2/C2.cs', jsonb('{{\"project\":\"P2\",\"kind\":\"Class\",\"start_line\":1,\"end_line\":50}}')),
               (5, 'fn:f1', {fun}, 'M1', 'src/P1/C1.cs', 'src/P1/C1.cs', jsonb('{{\"project\":\"P1\",\"start_line\":5,\"end_line\":15}}')),
               (6, 'fn:f2', {fun}, 'M2', 'src/P2/C2.cs', 'src/P2/C2.cs', jsonb('{{\"project\":\"P2\",\"start_line\":5,\"end_line\":15}}')),
               (7, 'fn:t1', {fun}, 'Test_M1', 'tests/T1.cs', 'tests/T1.cs', jsonb('{{\"project\":\"P1Tests\",\"is_test\":\"true\",\"start_line\":5,\"end_line\":15}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (3, 5, {has_method}, jsonb('{{}}')),
               (4, 6, {has_method}, jsonb('{{}}')),
               (7, 5, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed filter graph");

    let svc = AnalysisService::new(db.store());

    // 1. Filter by Project P1
    let report_p1 = svc
        .static_test_coverage(Some("P1"), None, None, 200)
        .expect("coverage P1");
    assert_eq!(report_p1.total_classes, 1);
    assert!(report_p1.covered_classes.iter().any(|c| c.name == "Class1"));
    assert!(report_p1.uncovered_classes.is_empty());

    // 2. Filter by Status covered
    let report_cov = svc
        .static_test_coverage(None, None, Some("covered"), 200)
        .expect("coverage covered");
    assert_eq!(report_cov.covered_classes.len(), 1);
    assert!(report_cov.uncovered_classes.is_empty());

    // 3. Filter by Status uncovered
    let report_uncov = svc
        .static_test_coverage(None, None, Some("uncovered"), 200)
        .expect("coverage uncovered");
    assert!(report_uncov.covered_classes.is_empty());
    assert_eq!(report_uncov.uncovered_classes.len(), 1);
    assert_eq!(report_uncov.uncovered_classes[0].name, "Class2");
}

#[test]
fn analyze_impact_multi_framework_generates_appropriate_commands() {
    let db = TempDb::new("multi_fw");
    let fun = NodeKind::Function.id();
    let calls = RelationshipKind::Calls.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'fn:py_target', {fun}, 'calc', 'calc.py', 'calc.py', jsonb('{{\"project\":\"app\",\"start_line\":1,\"end_line\":10}}')),
               (2, 'fn:py_test', {fun}, 'test_calc', 'tests/test_calc.py', 'tests/test_calc.py', jsonb('{{\"project\":\"app\",\"is_test\":\"true\",\"test_framework\":\"pytest\",\"start_line\":1,\"end_line\":10}}')),
               (3, 'fn:go_target', {fun}, 'Handle', 'handler.go', 'handler.go', jsonb('{{\"project\":\"app\",\"start_line\":1,\"end_line\":10}}')),
               (4, 'fn:go_test', {fun}, 'TestHandle', 'handler_test.go', 'handler_test.go', jsonb('{{\"project\":\"app\",\"is_test\":\"true\",\"test_framework\":\"gotest\",\"start_line\":1,\"end_line\":10}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (2, 1, {calls}, jsonb('{{}}')),
               (4, 3, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed multi-fw graph");

    let svc = AnalysisService::new(db.store());
    let report = svc
        .affected_tests(&[], &["calc", "Handle"], 6)
        .expect("affected_tests");

    assert_eq!(report.affected_tests.len(), 2);
    assert!(report.runner_commands.contains_key("pytest"));
    assert!(
        report.runner_commands["pytest"].contains("pytest tests/test_calc.py -k \"test_calc\""),
        "got: {}",
        report.runner_commands["pytest"]
    );
    assert!(report.runner_commands.contains_key("go"));
    assert!(
        report.runner_commands["go"].contains("go test ./... -run \"^(TestHandle)$\""),
        "got: {}",
        report.runner_commands["go"]
    );
}

#[test]
fn analyze_impact_when_all_tests_in_class_affected_collapses_to_class_name_filter() {
    let db = TempDb::new("all_class");
    let typ = NodeKind::Type.id();
    let fun = NodeKind::Function.id();
    let has_method = RelationshipKind::HasMethod.id();
    let calls = RelationshipKind::Calls.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'type:calc_svc', {typ}, 'Calculator', 'src/Calculator.cs', 'src/Calculator.cs', jsonb('{{\"project\":\"App\"}}')),
               (2, 'fn:calc_add', {fun}, 'Add', 'src/Calculator.cs', 'src/Calculator.cs', jsonb('{{\"project\":\"App\",\"start_line\":5,\"end_line\":10}}')),
               (3, 'type:calc_tests', {typ}, 'CalculatorTests', 'tests/CalculatorTests.cs', 'tests/CalculatorTests.cs', jsonb('{{\"project\":\"AppTests\"}}')),
               (4, 'fn:test_add1', {fun}, 'Test_Add_Positive', 'tests/CalculatorTests.cs', 'tests/CalculatorTests.cs', jsonb('{{\"project\":\"AppTests\",\"is_test\":\"true\",\"test_framework\":\"xunit\",\"start_line\":10,\"end_line\":15}}')),
               (5, 'fn:test_add2', {fun}, 'Test_Add_Negative', 'tests/CalculatorTests.cs', 'tests/CalculatorTests.cs', jsonb('{{\"project\":\"AppTests\",\"is_test\":\"true\",\"test_framework\":\"xunit\",\"start_line\":20,\"end_line\":25}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (3, 4, {has_method}, jsonb('{{}}')),
               (3, 5, {has_method}, jsonb('{{}}')),
               (4, 2, {calls}, jsonb('{{}}')),
               (5, 2, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed all class tests graph");

    let svc = AnalysisService::new(db.store());
    let report = svc.affected_tests(&[], &["Add"], 6).expect("affected_tests");

    assert_eq!(report.affected_tests.len(), 2);
    assert_eq!(report.groups.len(), 1);
    let group = &report.groups[0];
    assert_eq!(group.class_name.as_deref(), Some("CalculatorTests"));
    assert_eq!(group.affected_test_count, 2);
    assert_eq!(group.total_test_count, 2);
    assert!(group.all_tests_affected);

    assert_eq!(
        report.runner_commands.get("dotnet").map(String::as_str),
        Some("dotnet test --filter \"FullyQualifiedName~CalculatorTests\"")
    );

    let md = format_impact_markdown(&report);
    assert!(md.contains("All tests affected"));
    assert!(md.contains("CalculatorTests"));
}

#[test]
fn analyze_impact_when_subset_of_tests_in_class_affected_emits_method_level_filters() {
    let db = TempDb::new("subset_class");
    let typ = NodeKind::Type.id();
    let fun = NodeKind::Function.id();
    let has_method = RelationshipKind::HasMethod.id();
    let calls = RelationshipKind::Calls.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'fn:calc_add', {fun}, 'Add', 'src/Calculator.cs', 'src/Calculator.cs', jsonb('{{\"project\":\"App\",\"start_line\":5,\"end_line\":10}}')),
               (2, 'fn:calc_sub', {fun}, 'Sub', 'src/Calculator.cs', 'src/Calculator.cs', jsonb('{{\"project\":\"App\",\"start_line\":15,\"end_line\":20}}')),
               (3, 'type:calc_tests', {typ}, 'CalculatorTests', 'tests/CalculatorTests.cs', 'tests/CalculatorTests.cs', jsonb('{{\"project\":\"AppTests\"}}')),
               (4, 'fn:test_add', {fun}, 'Test_Add', 'tests/CalculatorTests.cs', 'tests/CalculatorTests.cs', jsonb('{{\"project\":\"AppTests\",\"is_test\":\"true\",\"test_framework\":\"xunit\",\"start_line\":10,\"end_line\":15}}')),
               (5, 'fn:test_sub', {fun}, 'Test_Sub', 'tests/CalculatorTests.cs', 'tests/CalculatorTests.cs', jsonb('{{\"project\":\"AppTests\",\"is_test\":\"true\",\"test_framework\":\"xunit\",\"start_line\":20,\"end_line\":25}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (3, 4, {has_method}, jsonb('{{}}')),
               (3, 5, {has_method}, jsonb('{{}}')),
               (4, 1, {calls}, jsonb('{{}}')),
               (5, 2, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed subset class tests graph");

    let svc = AnalysisService::new(db.store());
    let report = svc.affected_tests(&[], &["Add"], 6).expect("affected_tests");

    assert_eq!(report.affected_tests.len(), 1);
    assert_eq!(report.groups.len(), 1);
    let group = &report.groups[0];
    assert_eq!(group.class_name.as_deref(), Some("CalculatorTests"));
    assert_eq!(group.affected_test_count, 1);
    assert_eq!(group.total_test_count, 2);
    assert!(!group.all_tests_affected);

    assert_eq!(
        report.runner_commands.get("dotnet").map(String::as_str),
        Some("dotnet test --filter \"FullyQualifiedName~Test_Add\"")
    );
}

#[test]
fn analyze_impact_ignores_lifecycle_and_helper_methods_while_using_helpers_as_bridges() {
    let db = TempDb::new("lifecycle_bridge");
    let typ = NodeKind::Type.id();
    let fun = NodeKind::Function.id();
    let has_method = RelationshipKind::HasMethod.id();
    let calls = RelationshipKind::Calls.id();

    db.store()
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'fn:core_dowork', {fun}, 'DoWork', 'src/Core/Worker.cs', 'src/Core/Worker.cs', jsonb('{{\"project\":\"Core\",\"start_line\":10,\"end_line\":20}}')),
               (2, 'type:worker_tests', {typ}, 'WorkerTests', 'tests/WorkerTests.cs', 'tests/WorkerTests.cs', jsonb('{{\"project\":\"CoreTests\"}}')),
               (3, 'fn:setup', {fun}, 'OneTimeSetUp', 'tests/WorkerTests.cs', 'tests/WorkerTests.cs', jsonb('{{\"project\":\"CoreTests\",\"start_line\":5,\"end_line\":9}}')),
               (4, 'fn:helper', {fun}, 'RunCliAsync', 'tests/WorkerTests.cs', 'tests/WorkerTests.cs', jsonb('{{\"project\":\"CoreTests\",\"start_line\":11,\"end_line\":18}}')),
               (5, 'fn:real_test', {fun}, 'Test_DoWork_Success', 'tests/WorkerTests.cs', 'tests/WorkerTests.cs', jsonb('{{\"project\":\"CoreTests\",\"is_test\":\"true\",\"test_framework\":\"nunit\",\"start_line\":20,\"end_line\":30}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (2, 3, {has_method}, jsonb('{{}}')),
               (2, 4, {has_method}, jsonb('{{}}')),
               (2, 5, {has_method}, jsonb('{{}}')),
               (3, 1, {calls}, jsonb('{{}}')),
               (4, 1, {calls}, jsonb('{{}}')),
               (5, 4, {calls}, jsonb('{{}}'));"
        ))
        .expect("seed lifecycle bridge graph");

    let svc = AnalysisService::new(db.store());
    let report = svc
        .affected_tests(&[], &["DoWork"], 3)
        .expect("affected_tests");

    assert_eq!(report.affected_tests.len(), 1);
    let test = &report.affected_tests[0];
    assert_eq!(test.test_name, "Test_DoWork_Success");
    assert_eq!(test.depth, 2);
    assert_eq!(
        test.call_path.join(" → "),
        "Test_DoWork_Success → RunCliAsync → DoWork"
    );

    assert_eq!(report.groups.len(), 1);
    let group = &report.groups[0];
    assert_eq!(group.class_name.as_deref(), Some("WorkerTests"));
    assert_eq!(group.affected_test_count, 1);
    assert_eq!(group.total_test_count, 1);
    assert!(group.all_tests_affected);

    assert_eq!(
        report.runner_commands.get("dotnet").map(String::as_str),
        Some("dotnet test --filter \"FullyQualifiedName~WorkerTests\"")
    );
}

#[test]
fn build_runner_commands_mixed_dotnet_framework_labels_merges_all_filters_with_pipe() {
    let method1 = AffectedTestEntry {
        test_name: "Test_InspectDataLineage_Works".to_owned(),
        test_symbol: "McpIntegrationTests.Test_InspectDataLineage_Works".to_owned(),
        class_name: Some("McpIntegrationTests".to_owned()),
        file_path: "cli/tests/CodeExplorer.Tests/McpIntegrationTests.cs".to_owned(),
        start_line: 100,
        framework: "xUnit".to_owned(),
        depth: 1,
        reason: "Direct CALLS".to_owned(),
        call_path: vec![
            "Test_InspectDataLineage_Works".to_owned(),
            "InspectDataLineageAsync".to_owned(),
        ],
        affected_target: "InspectDataLineageAsync".to_owned(),
    };
    let method2 = AffectedTestEntry {
        test_name: "WebSocketServer_GetSymbols_HandlesRequestAndReplies".to_owned(),
        test_symbol: "WebSocketServerTests.WebSocketServer_GetSymbols_HandlesRequestAndReplies"
            .to_owned(),
        class_name: Some("WebSocketServerTests".to_owned()),
        file_path: "cli/tests/CodeExplorer.Tests/WebSocketServerTests.cs".to_owned(),
        start_line: 50,
        framework: "dotnet".to_owned(),
        depth: 1,
        reason: "Direct CALLS".to_owned(),
        call_path: vec![
            "WebSocketServer_GetSymbols_HandlesRequestAndReplies".to_owned(),
            "InspectDataLineageAsync".to_owned(),
        ],
        affected_target: "InspectDataLineageAsync".to_owned(),
    };

    let groups = vec![
        AffectedTestGroup {
            group_name: "McpIntegrationTests".to_owned(),
            class_name: Some("McpIntegrationTests".to_owned()),
            file_path: "cli/tests/CodeExplorer.Tests/McpIntegrationTests.cs".to_owned(),
            test_framework: "xUnit".to_owned(),
            affected_test_count: 1,
            total_test_count: 10,
            all_tests_affected: false,
            methods: vec![method1.clone()],
        },
        AffectedTestGroup {
            group_name: "WebSocketServerTests".to_owned(),
            class_name: Some("WebSocketServerTests".to_owned()),
            file_path: "cli/tests/CodeExplorer.Tests/WebSocketServerTests.cs".to_owned(),
            test_framework: "dotnet".to_owned(),
            affected_test_count: 4,
            total_test_count: 4,
            all_tests_affected: true,
            methods: vec![method2.clone()],
        },
    ];

    let commands = build_runner_commands_from_groups(&[method1, method2], &groups);
    assert_eq!(
        commands.get("dotnet").map(String::as_str),
        Some(
            "dotnet test --filter \"FullyQualifiedName~Test_InspectDataLineage_Works|FullyQualifiedName~WebSocketServerTests\""
        )
    );
}
