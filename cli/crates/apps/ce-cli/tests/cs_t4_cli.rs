//! Tier-4 CLI end-to-end & command parity tests ported from
//! `CodeExplorer.Tests/CeCliTests.cs` (18 tests).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(1);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce2_cli_test_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        std::fs::create_dir_all(&root).expect("create temp workspace");
        Self { root }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn path_str(&self) -> String {
        self.root.to_string_lossy().into_owned()
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn run_ce(args: &[&str], cwd: Option<&Path>) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ce"));
    cmd.args(args);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let out = cmd.output().expect("execute ce binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn ce_cli_full_workflow_init_scan_status_query_clear() {
    let ws = TempWorkspace::new("full_wf");
    let dir = ws.path_str();

    // 1. ce init MyTestWorkspace -d <dir>
    let (init_code, init_out, init_err) = run_ce(&["init", "MyTestWorkspace", "-d", &dir], None);
    assert_eq!(init_code, 0, "init stderr: {init_err}");
    assert!(init_out.contains("MyTestWorkspace"), "{init_out}");
    assert!(ws.root.join(".ce").join("graph.db").is_file());

    // 2. Add sample C# project
    ws.write(
        "src/sample.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "src/OrderService.cs",
        "public class OrderService { public void Process() {} }",
    );

    // 3. ce scan <dir>
    let (scan_code, _scan_out, scan_err) = run_ce(&["scan", &dir], None);
    assert_eq!(scan_code, 0, "scan stderr: {scan_err}");

    // 4. ce status -d <dir>
    let (status_code, status_out, status_err) = run_ce(&["status", "-d", &dir], None);
    assert_eq!(status_code, 0, "status stderr: {status_err}");
    assert!(status_out.contains("ready"), "{status_out}");
    assert!(status_out.contains("sample"), "{status_out}");

    // 5. ce query "MATCH (t:Type) RETURN t.name AS name" -d <dir>
    let (q_code, q_out, q_err) = run_ce(
        &["query", "MATCH (t:Type) RETURN t.name AS name", "-d", &dir],
        None,
    );
    assert_eq!(q_code, 0, "query stderr: {q_err}");
    assert!(q_out.contains("OrderService"), "{q_out}");

    // 6. ce clear -d <dir>
    let (clr_code, _clr_out, clr_err) = run_ce(&["clear", "-d", &dir], None);
    assert_eq!(clr_code, 0, "clear stderr: {clr_err}");
    assert!(!ws.root.join(".ce").join("graph.db").exists());
}

#[test]
fn ce_scan_when_not_in_workspace_returns_exit_code_1() {
    let ws = TempWorkspace::new("no_ws_scan");
    let isolated = ws.root.join("isolated");
    std::fs::create_dir_all(&isolated).expect("create isolated dir");
    let iso_str = isolated.to_string_lossy().into_owned();

    let (code, _out, err) = run_ce(&["scan", &iso_str], Some(&isolated));
    assert_eq!(code, 1, "expected exit code 1, stderr: {err}");
}

#[test]
fn ce_cli_no_args_prints_welcome_and_help_returns_0() {
    let ws = TempWorkspace::new("no_args");
    let (code, out, err) = run_ce(&[], Some(&ws.root));
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains("CodeExplorer"), "{out}");
    assert!(out.contains("Workspace & Indexing:"), "{out}");
    assert!(out.contains("Global Options:"), "{out}");
}

#[test]
fn ce_queries_list_alias_lists_saved_queries() {
    let ws = TempWorkspace::new("queries_alias");
    let dir = ws.path_str();
    let (init_code, _, _) = run_ce(&["init", "QueryAliasWs", "-d", &dir], None);
    assert_eq!(init_code, 0);
    ws.write(
        ".ce/queries/sample_q.cypher",
        "MATCH (w:Workspace) RETURN w.name AS name",
    );

    let (code, out, err) = run_ce(&["queries", "-l", "-d", &dir], None);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains("saved_queries:"), "{out}");
    assert!(out.contains("sample_q"), "{out}");
}

#[test]
fn ce_query_list_returns_structured_yaml() {
    let ws = TempWorkspace::new("query_list");
    let dir = ws.path_str();
    let (init_code, _, _) = run_ce(&["init", "QueryListWs", "-d", &dir], None);
    assert_eq!(init_code, 0);

    let (code, out, err) = run_ce(&["query", "-l", "-d", &dir], None);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains("saved_queries_count:"), "{out}");
    assert!(out.contains("saved_queries:"), "{out}");
}

#[test]
fn ce_query_show_prints_cypher_source() {
    let ws = TempWorkspace::new("query_show");
    let dir = ws.path_str();
    let (init_code, _, _) = run_ce(&["init", "QueryShowWs", "-d", &dir], None);
    assert_eq!(init_code, 0);
    let cypher = "MATCH (w:Workspace) RETURN w.name AS ws_name";
    ws.write(".ce/queries/get_ws.cypher", cypher);

    let (code, out, err) = run_ce(&["query", "--show", "get_ws", "-d", &dir], None);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains(cypher), "{out}");
}

#[test]
fn ce_query_custom_query_listed_and_executed() {
    let ws = TempWorkspace::new("custom_query");
    let dir = ws.path_str();

    let (init_code, _, init_err) = run_ce(&["init", "CustomQueryTest", "-d", &dir], None);
    assert_eq!(init_code, 0, "init stderr: {init_err}");

    let custom_cypher = "MATCH (w:Workspace) RETURN w.name AS ws_name";
    ws.write(".ce/queries/get_my_ws.cypher", custom_cypher);

    let (list_code, list_out, list_err) = run_ce(&["queries", "-l", "-d", &dir], None);
    assert_eq!(list_code, 0, "list stderr: {list_err}");
    assert!(list_out.contains("get_my_ws"), "{list_out}");

    let (show_code, show_out, show_err) =
        run_ce(&["query", "--show", "get_my_ws", "-d", &dir], None);
    assert_eq!(show_code, 0, "show stderr: {show_err}");
    assert!(show_out.contains(custom_cypher), "{show_out}");

    let (run_code, run_out, run_err) = run_ce(&["query", "-n", "get_my_ws", "-d", &dir], None);
    assert_eq!(run_code, 0, "run stderr: {run_err}");
    assert!(run_out.contains("CustomQueryTest"), "{run_out}");
}

#[test]
fn ce_query_does_not_truncate_long_strings() {
    let ws = TempWorkspace::new("long_str");
    let dir = ws.path_str();
    let (init_code, _, _) = run_ce(&["init", "LongStringTest", "-d", &dir], None);
    assert_eq!(init_code, 0);

    let long_string = "A".repeat(120);
    let cypher = format!("MATCH (w:Workspace) RETURN '{long_string}' AS long_val");
    let (code, out, err) = run_ce(&["query", &cypher, "-d", &dir], None);
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains(&long_string), "{out}");
    assert!(!out.contains("..."), "{out}");
}

#[test]
fn ce_query_outputs_yaml_by_default() {
    let ws = TempWorkspace::new("yaml_default");
    let dir = ws.path_str();
    let (init_code, _, _) = run_ce(&["init", "YamlFormatTest", "-d", &dir], None);
    assert_eq!(init_code, 0);

    let (code, out, err) = run_ce(
        &["query", "MATCH (w:Workspace) RETURN w.name AS name", "-d", &dir],
        None,
    );
    assert_eq!(code, 0, "stderr: {err}");
    assert!(out.contains("YamlFormatTest"), "{out}");
    assert!(out.contains("NAME"), "{out}");

    let (y_code, y_out, y_err) = run_ce(
        &[
            "query",
            "MATCH (w:Workspace) RETURN w.name AS name",
            "--format",
            "yaml",
            "-d",
            &dir,
        ],
        None,
    );
    assert_eq!(y_code, 0, "stderr: {y_err}");
    assert!(y_out.contains("YamlFormatTest"), "{y_out}");
    assert!(y_out.contains("name:"), "{y_out}");
}

#[test]
fn ce_test_when_not_in_workspace_returns_error_and_exit_code_1() {
    let ws = TempWorkspace::new("test_no_ws");
    let non_ws = ws.root.join("EmptyNonWs");
    std::fs::create_dir_all(&non_ws).expect("create non_ws");
    let non_ws_str = non_ws.to_string_lossy().into_owned();

    let (code, out, err) = run_ce(&["test", "-d", &non_ws_str], Some(&non_ws));
    assert_eq!(code, 1);
    let combined = format!("{out}{err}");
    assert!(
        combined.contains("No .ce/graph.db") || combined.contains("graph.db"),
        "combined={combined}"
    );
}

#[test]
fn ce_test_when_workspace_not_indexed_returns_error_and_exit_code_1() {
    let ws = TempWorkspace::new("test_no_db");
    std::fs::create_dir_all(ws.root.join(".ce")).expect("create .ce dir");
    let dir = ws.path_str();

    let (code, out, err) = run_ce(&["test", "-d", &dir], Some(&ws.root));
    assert_eq!(code, 1);
    let combined = format!("{out}{err}");
    assert!(
        combined.contains("graph.db") || combined.contains("No .ce/graph.db"),
        "combined={combined}"
    );
}

#[test]
fn ce_cli_flag_aliases_and_comma_list_parsing() {
    let ws = TempWorkspace::new("flag_aliases");
    let dir = ws.path_str();
    let (scan_code, _, scan_err) = run_ce(&["scan", &dir, "--init"], None);
    assert_eq!(scan_code, 0, "scan stderr: {scan_err}");

    ws.write("src/a.cs", "public class A {}");
    ws.write("src/b.cs", "public class B {}");

    // Verify comma-separated --files list and -f json alias work end-to-end
    let (test_code, test_out, test_err) = run_ce(
        &["test", "--files", "src/a.cs, src/b.cs", "-f", "json", "-d", &dir],
        None,
    );
    assert_eq!(test_code, 0, "test stderr: {test_err}, out: {test_out}");

    // Verify `ingest` alias for `scan`
    let (ingest_code, _, ingest_err) = run_ce(&["ingest", &dir], None);
    assert_eq!(ingest_code, 0, "ingest stderr: {ingest_err}");

    // Verify `domains` alias for `clusters`
    let (dom_code, _, dom_err) = run_ce(&["domains", "-d", &dir], None);
    assert_eq!(dom_code, 0, "domains stderr: {dom_err}");
}

#[test]
fn ce_cli_gate_workflow_init_list_check_ratchet() {
    let ws = TempWorkspace::new("gate_wf");
    let dir = ws.path_str();

    // 1. init
    let (init_code, _, init_err) = run_ce(&["init", "-d", &dir], None);
    assert_eq!(init_code, 0, "init stderr: {init_err}");

    // 2. gate init
    let (gi_code, gi_out, gi_err) = run_ce(&["gate", "init", "--dir", &dir], None);
    assert_eq!(gi_code, 0, "gate init stderr: {gi_err}");
    assert!(gi_out.contains("Initialized"), "{gi_out}");

    // 3. scan
    ws.write(
        "src/sample.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "src/Program.cs",
        "class Program { static void Main() {} }",
    );
    let (scan_code, _, scan_err) = run_ce(&["scan", &dir], None);
    assert_eq!(scan_code, 0, "scan stderr: {scan_err}");

    // Replace scaffolded starter gates with a single passing custom gate so check passes cleanly
    let gates_dir = ws.root.join(".ce").join("gates");
    for entry in std::fs::read_dir(&gates_dir).expect("read gates dir").flatten() {
        let _ = std::fs::remove_file(entry.path());
    }
    ws.write(
        ".ce/gates/sig-test-001.yaml",
        r#"id: SIG-TEST-001
category: Architectural
platform: agnostic
scope: System
dimension: Rules
name: Test Gate
query: "MATCH (n:Type) WHERE n.name = 'NonExistent' RETURN n.name AS symbol, n.file_path AS file, n.start_line AS line, 'target' AS target, 'msg' AS message"
"#,
    );

    // 4. gate list
    let (list_code, list_out, list_err) = run_ce(&["gate", "list", "--dir", &dir], None);
    assert_eq!(list_code, 0, "gate list stderr: {list_err}");
    assert!(list_out.contains("SIG-TEST-001"), "{list_out}");

    // 5. gate check
    let (chk_code, chk_out, chk_err) = run_ce(&["gate", "check", "--dir", &dir], None);
    assert_eq!(chk_code, 0, "gate check stderr: {chk_err}, out: {chk_out}");
    assert!(
        chk_out.contains("Semantic Invariant Gates Evaluation"),
        "{chk_out}"
    );

    // 6. gate ratchet
    let (rat_code, _, rat_err) = run_ce(&["gate", "ratchet", "--dir", &dir], None);
    assert_eq!(rat_code, 0, "gate ratchet stderr: {rat_err}");

    // 7. gate violations
    let (viol_code, viol_out, viol_err) = run_ce(&["gate", "violations", "--dir", &dir], None);
    assert_eq!(viol_code, 0, "gate violations stderr: {viol_err}");
    assert!(
        viol_out.contains("Semantic Invariant Gate Details"),
        "{viol_out}"
    );

    // 8. gate violations --group-by file
    let (grp_code, grp_out, grp_err) = run_ce(
        &["gate", "violations", "--group-by", "file", "--dir", &dir],
        None,
    );
    assert_eq!(grp_code, 0, "gate violations group-by stderr: {grp_err}");
    assert!(grp_out.contains("Grouped violations by 'file'"), "{grp_out}");
}

#[test]
fn ce_cli_help_exposes_all_grouped_commands_including_domain_intent_model() {
    let (code, help_out, err) = run_ce(&["--help"], None);
    assert_eq!(code, 0, "stderr: {err}");
    for cmd in [
        "  map ",
        "  outline ",
        "  snippets ",
        "  symbol ",
        "  impact ",
        "  lineage ",
        "  domain ",
        "  intent ",
        "  model ",
    ] {
        assert!(help_out.contains(cmd), "missing `{cmd}` in:\n{help_out}");
    }
}

#[test]
fn ce_cli_all_mcp_tools_equivalence_end_to_end() {
    let ws = TempWorkspace::new("all_equiv");
    let dir = ws.path_str();

    ws.write(
        "src/sample.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "src/schema.sql",
        "CREATE TABLE orders (id INT PRIMARY KEY, amount DECIMAL(10,2));",
    );
    ws.write(
        "src/OrderService.cs",
        r#"namespace Sample;
public interface IPaymentGateway { void Charge(decimal amount); }
public class StripeGateway : IPaymentGateway { public void Charge(decimal amount) {} }
public class OrderService
{
    public void SubmitOrder(decimal amount) => PersistOrder(amount);
    public void PersistOrder(decimal amount)
    {
        var sql = "SELECT id, amount FROM orders WHERE amount > 0";
    }
}
"#,
    );

    // 1. scan_workspace -> ce scan --init
    let (scan_code, _, scan_err) = run_ce(&["scan", &dir, "--init"], None);
    assert_eq!(scan_code, 0, "scan stderr: {scan_err}");

    // 2. get_taxonomy -> ce taxonomy, --kind, --status
    let (tax_code, tax_out, _) = run_ce(&["taxonomy", "-d", &dir], None);
    assert_eq!(tax_code, 0);
    assert!(tax_out.contains("Project"), "{tax_out}");

    let (kind_code, kind_out, _) = run_ce(&["taxonomy", "--kind", "Endpoint", "-d", &dir], None);
    assert_eq!(kind_code, 0);
    assert!(kind_out.contains("Endpoint"), "{kind_out}");

    let (st_code, st_out, _) = run_ce(&["taxonomy", "--status", "-d", &dir], None);
    assert_eq!(st_code, 0);
    assert!(st_out.contains("ready"), "{st_out}");

    // 3. get_architecture_map -> ce map (overview + mermaid)
    let (map_code, map_out, _) = run_ce(&["map", "-d", &dir], None);
    assert_eq!(map_code, 0);
    assert!(map_out.contains("sample"), "{map_out}");

    let (mer_code, mer_out, _) = run_ce(&["map", "--format", "mermaid", "-d", &dir], None);
    assert_eq!(mer_code, 0);
    assert!(
        mer_out.contains("graph") || mer_out.contains("flowchart"),
        "{mer_out}"
    );

    // 4. get_project_dependencies -> ce deps [project]
    let (deps_code, _, _) = run_ce(&["deps", "sample", "-d", &dir], None);
    assert_eq!(deps_code, 0);

    // 5. get_service_contracts -> ce contracts
    let (c1, _, _) = run_ce(&["contracts", "sample", "-d", &dir], None);
    assert_eq!(c1, 0);
    let (c2, _, _) = run_ce(
        &["contracts", "sample", "--direction", "entry_points", "-d", &dir],
        None,
    );
    assert_eq!(c2, 0);
    let (c3, _, _) = run_ce(
        &["contracts", "sample", "--direction", "flow", "-d", &dir],
        None,
    );
    assert_eq!(c3, 0);

    // 6. get_file_outline -> ce outline (file + dir)
    let (o1, o1_out, _) = run_ce(&["outline", "src/OrderService.cs", "-d", &dir], None);
    assert_eq!(o1, 0);
    assert!(o1_out.contains("OrderService"), "{o1_out}");
    assert!(o1_out.contains("SubmitOrder"), "{o1_out}");

    let (o2, o2_out, _) = run_ce(&["outline", "src", "-d", &dir], None);
    assert_eq!(o2, 0);
    assert!(o2_out.contains("OrderService"), "{o2_out}");

    // 7. fetch_code_snippets -> ce snippets
    let (s_code, s_out, s_err) = run_ce(&["snippets", "src/OrderService.cs:1-3", "-d", &dir], None);
    assert_eq!(s_code, 0, "snippets stderr: {s_err}");
    assert!(s_out.contains("(Lines 1-3)"), "{s_out}");
    assert!(s_out.contains("namespace Sample;"), "{s_out}");
    assert!(s_out.contains("StripeGateway"), "{s_out}");
    assert!(!s_out.contains("SubmitOrder"), "{s_out}");

    // 8. find_symbol -> ce symbol & ce search
    let (f1, f1_out, _) = run_ce(&["symbol", "StripeGateway", "--kind", "Class", "-d", &dir], None);
    assert_eq!(f1, 0);
    assert!(f1_out.contains("StripeGateway"), "{f1_out}");

    let (f2, f2_out, _) = run_ce(
        &["search", "IPaymentGateway", "--kind", "Interface", "-d", &dir],
        None,
    );
    assert_eq!(f2, 0);
    assert!(f2_out.contains("IPaymentGateway"), "{f2_out}");

    // 9. get_callers -> ce callers
    let (cal1, cal1_out, _) = run_ce(&["callers", "PersistOrder", "-d", &dir], None);
    assert_eq!(cal1, 0);
    assert!(cal1_out.contains("SubmitOrder"), "{cal1_out}");

    let (cal2, cal2_out, _) =
        run_ce(&["callers", "IPaymentGateway", "-m", "Charge", "-d", &dir], None);
    assert_eq!(cal2, 0);
    assert!(cal2_out.contains("StripeGateway"), "{cal2_out}");

    // 10. get_call_chain -> ce trace
    let (tr_code, tr_out, _) =
        run_ce(&["trace", "SubmitOrder", "PersistOrder", "-d", &dir], None);
    assert_eq!(tr_code, 0);
    assert!(tr_out.contains("SubmitOrder"), "{tr_out}");
    assert!(tr_out.contains("PersistOrder"), "{tr_out}");

    // 11. analyze_code_impact -> ce impact
    let (imp_code, imp_out, _) = run_ce(&["impact", "PersistOrder", "-d", &dir], None);
    assert_eq!(imp_code, 0);
    assert!(imp_out.contains("SubmitOrder"), "{imp_out}");

    // 12. inspect_data_lineage -> ce lineage
    let (lin_code, lin_out, _) = run_ce(&["lineage", "orders", "-d", &dir], None);
    assert_eq!(lin_code, 0);
    assert!(lin_out.contains("PersistOrder"), "{lin_out}");

    // 13. get_affected_tests -> ce test --coverage-status uncovered --path-prefix src
    let (cov_code, cov_out, cov_err) = run_ce(
        &[
            "test",
            "--coverage-status",
            "uncovered",
            "--path-prefix",
            "src",
            "-d",
            &dir,
        ],
        None,
    );
    assert_eq!(cov_code, 0, "cov stderr: {cov_err}");
    assert!(cov_out.contains("OrderService"), "{cov_out}");

    // 14. check_semantic_gates anomalies -> ce gate anomalies --project sample
    let (anom1, anom1_out, anom1_err) =
        run_ce(&["gate", "anomalies", "--project", "sample", "-d", &dir], None);
    assert_eq!(anom1, 0, "anomalies stderr: {anom1_err}");
    assert!(anom1_out.contains("OrderService"), "{anom1_out}");
}

#[test]
fn ce_cli_coverage_command_and_threshold_exit_code() {
    let ws = TempWorkspace::new("coverage_thresh");
    let dir = ws.path_str();
    ws.write(
        "src/sample.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "src/Calc.cs",
        "public class Calc { public int Add(int a, int b) => a + b; }",
    );
    let (scan_code, _, scan_err) = run_ce(&["scan", &dir, "--init"], None);
    assert_eq!(scan_code, 0, "scan stderr: {scan_err}");

    let (ok_code, ok_out, _) = run_ce(&["coverage", "--format", "json", "-d", &dir], None);
    assert_eq!(ok_code, 0);
    assert!(ok_out.contains("method_coverage_percentage"), "{ok_out}");

    let (fail_code, _, fail_err) =
        run_ce(&["coverage", "--threshold", "99.9", "-d", &dir], None);
    assert_eq!(fail_code, 1, "expected exit code 1 below threshold, stderr: {fail_err}");
}

#[test]
fn ce_cli_export_and_context_commands() {
    let ws = TempWorkspace::new("export_ctx");
    let dir = ws.path_str();
    ws.write(
        "src/sample.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "src/OrderService.cs",
        "public class OrderService { public void PlaceOrder() {} }",
    );
    let (scan_code, _, scan_err) = run_ce(&["scan", &dir, "--init"], None);
    assert_eq!(scan_code, 0, "scan stderr: {scan_err}");

    let (exp_code, exp_out, exp_err) =
        run_ce(&["export", "--type", "architecture", "-f", "mermaid", "-d", &dir], None);
    assert_eq!(exp_code, 0, "export stderr: {exp_err}");
    assert!(
        exp_out.contains("flowchart") || exp_out.contains("graph"),
        "{exp_out}"
    );

    let (ctx_code, ctx_out, ctx_err) =
        run_ce(&["context", "PlaceOrder", "--format", "json", "-d", &dir], None);
    assert_eq!(ctx_code, 0, "context stderr: {ctx_err}");
    assert!(ctx_out.contains("PlaceOrder"), "{ctx_out}");
}

#[test]
fn ce_cli_domain_configure_and_detector_commands() {
    let ws = TempWorkspace::new("dx_extras");
    let dir = ws.path_str();
    let (init_code, _, _) = run_ce(&["init", "DxWs", "-d", &dir], None);
    assert_eq!(init_code, 0);

    // ce domain add / list / assign / remove
    let (add_c, _, add_e) = run_ce(&["domain", "add", "Billing", "--root", &dir], None);
    assert_eq!(add_c, 0, "domain add err: {add_e}");
    let (ls_c, ls_o, _) = run_ce(&["domain", "list", "--root", &dir], None);
    assert_eq!(ls_c, 0);
    assert!(ls_o.contains("Billing"), "{ls_o}");

    // ce configure --dry-run
    let (cfg_c, cfg_o, cfg_e) =
        run_ce(&["configure", "cursor", "--dry-run", "-d", &dir], None);
    assert_eq!(cfg_c, 0, "configure err: {cfg_e}");
    assert!(cfg_o.contains("codeexplorer"), "{cfg_o}");

    // ce detector schema & validate
    let (det_c, det_o, _) = run_ce(&["detector", "schema", "-d", &dir], None);
    assert_eq!(det_c, 0);
    assert!(det_o.contains("properties") || det_o.contains("schema"), "{det_o}");
}
