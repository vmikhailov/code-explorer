//! Ported Tier-1 `IncrementalIndexingTests` (14 remaining methods, excluding the 4
//! already covered in `cs_ported_tier1.rs`: `Test_IsCandidateSourceFile_Preserves_test_env_js_And_test_calculation_ts`,
//! `Test_WorkspaceFileFilter_PackagesDirectory_NotExcluded_ForMonorepos_And_Excluded_ForLegacyNuGet` monorepo part,
//! `Test_AddedCall_ProducesOutgoingCallDiffOnly`, and `Test_FileRegistry_ComputeChangeset_DetectsAddedModifiedDeleted`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::discovery::{discover_workspace, sha256_normalized_hex};
use ce_indexing::{IndexOptions, IndexStats, IndexerV2, SemanticsRegistry};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_storage::{GraphStore, IndexedGraphWriter};

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&GoPlatform);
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
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t1_inc_{tag}_{}_{}_{}",
            std::process::id(),
            seq,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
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

    fn scan_with_stats(&self, clear: bool) -> (GraphStore, IndexStats) {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = clear;
        let stats = IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        let store = GraphStore::open_read_only(&self.db).expect("open db");
        (store, stats)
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

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

fn strip_line_suffix(id: &str) -> String {
    if (id.starts_with("mb:") || id.contains(":Member:"))
        && let Some((head, tail)) = id.rsplit_once('@')
        && tail.chars().all(|c| c.is_ascii_digit())
    {
        return head.to_owned();
    }
    id.to_owned()
}

fn structural_signature(store: &GraphStore) -> (BTreeSet<String>, BTreeSet<(String, String)>) {
    let symbols: BTreeSet<String> = query_strings(
        store,
        "MATCH (n) WHERE labels(n)[0] IN ['Type', 'Function', 'Member', 'Endpoint'] RETURN n.id",
    )
    .into_iter()
    .map(|id| strip_line_suffix(&id))
    .collect();
    let empty = BTreeMap::new();
    let rels: BTreeSet<(String, String)> = store
        .execute_cypher(
            "MATCH (a)-[r]->(b) WHERE labels(a)[0] IN ['Type','Function'] AND type(r) IN ['CALLS','USES_TYPE','EXPOSED_BY'] RETURN a.id, b.id",
            &empty,
        )
        .expect("rel query")
        .rows
        .into_iter()
        .map(|r| (strip_line_suffix(&str_cell(&r[0])), strip_line_suffix(&str_cell(&r[1]))))
        .collect();
    (symbols, rels)
}

// ============================================================================
// 1. Test_HashUtility_Normalizes_Crlf_And_Lf
// ============================================================================

#[test]
fn t1_hash_utility_normalizes_crlf_and_lf() {
    let crlf = b"function add(a, b) {\r\n    return a + b;\r\n}\r\n";
    let lf = b"function add(a, b) {\n    return a + b;\n}\n";

    let hash_crlf = sha256_normalized_hex(crlf);
    let hash_lf = sha256_normalized_hex(lf);

    assert_eq!(hash_crlf, hash_lf);
    assert_eq!(hash_crlf.len(), 64);
}

// ============================================================================
// 2. Test_LogicOnlyChange_2Plus2_ProducesZeroStructuralChanges
// ============================================================================

#[test]
fn t1_logic_only_change_2_plus_2_produces_zero_structural_changes() {
    let ws = TempWorkspace::new("logic_2plus2");
    ws.write(
        "CalcApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Calculator.cs",
        "namespace MathLib;\npublic class Calculator {\n    public int Calculate(int a) {\n        Logger.Log(a);\n        return 1 + 1;\n    }\n}\n",
    );

    let (store1, stats1) = ws.scan_with_stats(true);
    let sig1 = structural_signature(&store1);
    drop(store1);

    ws.write(
        "Calculator.cs",
        "namespace MathLib;\npublic class Calculator {\n    public int Calculate(int a) {\n        Logger.Log(a);\n        return 2 + 2;\n    }\n}\n",
    );
    let (store2, stats2) = ws.scan_with_stats(false);
    let sig2 = structural_signature(&store2);

    assert_eq!(sig1, sig2, "logic-only edit (1+1 -> 2+2) must not alter structural symbols or edges");
    assert_eq!(
        stats1.nodes_written, stats2.nodes_written,
        "logic-only edit must preserve total node count"
    );
}

// ============================================================================
// 3. Test_LineShift_ProducesZeroGraphStructuralChanges
// ============================================================================

#[test]
fn t1_line_shift_produces_zero_graph_structural_changes() {
    let ws = TempWorkspace::new("line_shift");
    ws.write(
        "ShiftApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "FooClass.cs",
        "public class FooClass {\n    public void Foo() {\n        var x = 1;\n    }\n}\n",
    );

    let (store1, stats1) = ws.scan_with_stats(true);
    let sig1 = structural_signature(&store1);
    let line1 = query_rows(&store1, "MATCH (f:Function {name: 'Foo'}) RETURN f.start_line")[0][0]
        .as_i64()
        .expect("start_line");
    drop(store1);

    ws.write(
        "FooClass.cs",
        "\npublic class FooClass {\n    public void Foo() {\n        var x = 1;\n    }\n}\n",
    );
    let (store2, stats2) = ws.scan_with_stats(false);
    let sig2 = structural_signature(&store2);
    let line2 = query_rows(&store2, "MATCH (f:Function {name: 'Foo'}) RETURN f.start_line")[0][0]
        .as_i64()
        .expect("start_line");

    assert_eq!(line2, line1 + 1, "start_line should shift by +1");
    assert_eq!(sig1, sig2, "line shift must produce zero structural symbol/edge diffs");
    assert_eq!(stats1.nodes_written, stats2.nodes_written);
}

// ============================================================================
// 4. Test_FileRegistry_ComputeChangeset_ComparesTimeAndSizeBeforeStreamingChecksum
// ============================================================================

#[test]
fn t1_file_registry_compares_time_and_size_before_streaming_checksum() {
    let ws = TempWorkspace::new("time_size_sha");
    ws.write("unchanged.cs", "class Unchanged { int F() => 100; }");
    ws.write(
        "size_changed_same_time.cs",
        "class SizeChanged { int F() => 100; }",
    );
    ws.write(
        "touched_same_size.cs",
        "class TouchedSameSize { int F() => 100; }",
    );
    ws.write(
        "edited_same_size.cs",
        "class EditedSameSize { int F() => 100; }",
    );

    let (_store1, _) = ws.scan_with_stats(true);
    let reg1 = IndexedGraphWriter::load_file_registry(&ws.db)
        .expect("load reg")
        .expect("reg exists");

    // Helper: touch-only test first to verify `touched_same_size.cs` skips rebuild via streaming SHA-256
    let touched_path = ws.root.join("touched_same_size.cs");
    let orig_meta = std::fs::metadata(&touched_path).expect("meta");
    let orig_mtime = orig_meta.modified().expect("mtime");
    let shifted_time = orig_mtime + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&touched_path)
        .expect("open")
        .set_modified(shifted_time)
        .expect("set_modified");

    let env = &*ENV;
    let opts = IndexOptions::new(&ws.root, &ws.db);
    let disc_touched = discover_workspace(&opts, &env.parsers, Some(&reg1)).expect("discover");
    let touched_df = disc_touched
        .files
        .iter()
        .find(|f| f.rel_path == "touched_same_size.cs")
        .expect("touched df");
    assert!(
        touched_df.cached_hash.is_some(),
        "touched_same_size.cs with shifted mtime and identical bytes must reuse cached hash via streaming SHA-256"
    );

    let (_store_noop, stats_noop) = ws.scan_with_stats(false);
    assert!(
        stats_noop.was_noop_fast_path,
        "touching file without changing bytes must hit no-op fast path"
    );

    // Now test size_changed_same_time.cs (restore original mtime, change size)
    let size_path = ws.root.join("size_changed_same_time.cs");
    let size_orig_mtime = std::fs::metadata(&size_path)
        .expect("meta")
        .modified()
        .expect("mtime");
    std::fs::write(&size_path, "class SizeChanged { int F() => 100000; }").expect("write");
    std::fs::File::options()
        .write(true)
        .open(&size_path)
        .expect("open")
        .set_modified(size_orig_mtime)
        .expect("restore mtime");

    // And edited_same_size.cs (shift mtime, change bytes with identical length)
    let edited_path = ws.root.join("edited_same_size.cs");
    let edited_orig_mtime = std::fs::metadata(&edited_path)
        .expect("meta")
        .modified()
        .expect("mtime");
    std::fs::write(&edited_path, "class EditedSameSize { int F() => 200; }").expect("write");
    std::fs::File::options()
        .write(true)
        .open(&edited_path)
        .expect("open")
        .set_modified(edited_orig_mtime + std::time::Duration::from_secs(5))
        .expect("shift mtime");

    let disc_changed = discover_workspace(&opts, &env.parsers, Some(&reg1)).expect("discover");
    let by_path: BTreeMap<&str, bool> = disc_changed
        .files
        .iter()
        .map(|f| (f.rel_path.as_str(), f.cached_hash.is_some()))
        .collect();
    assert_eq!(by_path.get("unchanged.cs"), Some(&true));
    assert_eq!(
        by_path.get("size_changed_same_time.cs"),
        Some(&false),
        "size mismatch must immediately flag file as modified even with identical mtime"
    );
    assert_eq!(
        by_path.get("touched_same_size.cs"),
        Some(&true),
        "same size + matching streamed SHA-256 must skip modification"
    );
    assert_eq!(
        by_path.get("edited_same_size.cs"),
        Some(&false),
        "same size + differing streamed SHA-256 must flag file as modified"
    );
}

// ============================================================================
// 5. Test_FileWatcher_DebouncesMultipleRapidEvents
// ============================================================================

#[test]
fn t1_file_watcher_rapid_edits_converge_incrementally() {
    let ws = TempWorkspace::new("rapid_watch");
    ws.write("App.csproj", r#"<Project Sdk="Microsoft.NET.Sdk" />"#);
    let (_s0, _) = ws.scan_with_stats(true);

    // Simulate 5 rapid file creations before an incremental scan batch
    for i in 0..5 {
        ws.write(
            &format!("File_{i}.cs"),
            &format!("public class Rapid{i} {{ public void M{i}() {{}} }}\n"),
        );
    }

    let (store1, stats1) = ws.scan_with_stats(false);
    assert!(!stats1.was_noop_fast_path);
    assert_eq!(stats1.files_parsed, 5);
    let fns: BTreeSet<String> = query_strings(&store1, "MATCH (f:Function) RETURN f.name")
        .into_iter()
        .collect();
    for i in 0..5 {
        assert!(fns.contains(&format!("M{i}")), "missing M{i}; got {fns:?}");
    }
    drop(store1);

    let (_store2, stats2) = ws.scan_with_stats(false);
    assert!(stats2.was_noop_fast_path);
}

// ============================================================================
// 6. Test_TryBuildSnapshot_ExtractsMethodsAndReferencesFromCSharpSource
// ============================================================================

#[test]
fn t1_try_build_snapshot_extracts_methods_and_references_from_csharp() {
    let ws = TempWorkspace::new("cs_snapshot");
    ws.write(
        "SampleApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "SampleService.cs",
        "namespace MyNamespace;\n\npublic class SampleService\n{\n    public void Process()\n    {\n        System.Console.WriteLine(\"Hello\");\n    }\n}\n",
    );

    let (store, _) = ws.scan_with_stats(true);
    let types = query_strings(&store, "MATCH (t:Type) RETURN t.name");
    assert!(types.iter().any(|t| t == "SampleService"), "got {types:?}");

    let fn_rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'Process'}) RETURN f.start_line, f.qualified_name",
    );
    assert!(!fn_rows.is_empty(), "Process method must be extracted");
    assert!(
        fn_rows[0][0].as_i64().unwrap_or(0) > 0,
        "Process start_line must be > 0"
    );

    let apis = query_strings(
        &store,
        "MATCH (f:Function {name: 'Process'})-[:CALLS]->(a:ApiInUse) RETURN a.name",
    );
    let lits = query_strings(
        &store,
        "MATCH (f:Function {name: 'Process'})-[:PASSES_LITERAL]->(l:CallLiteral) RETURN l.value",
    );
    assert!(
        apis.iter().any(|a| a.contains("WriteLine")) || !lits.is_empty(),
        "Process should capture Console.WriteLine reference or call literal; apis={apis:?}, lits={lits:?}"
    );
}

// ============================================================================
// 7. Test_EndToEnd_LogicOnlyEdit_SkipsGraphChanges
// ============================================================================

#[test]
fn t1_end_to_end_logic_only_edit_skips_graph_changes() {
    let ws = TempWorkspace::new("e2e_logic_edit");
    ws.write(
        "Calc.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net9.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Calculator.cs",
        "namespace MathLib;\n\npublic class Calculator\n{\n    public int Add(int a, int b)\n    {\n        return a + b;\n    }\n}\n",
    );

    let (store1, stats1) = ws.scan_with_stats(true);
    let sig1 = structural_signature(&store1);
    drop(store1);

    ws.write(
        "Calculator.cs",
        "namespace MathLib;\n\npublic class Calculator\n{\n    public int Add(int a, int b)\n    {\n        // 2+2 internal logic modification without changing any calls or signatures\n        return 2 + 2;\n    }\n}\n",
    );

    let (store2, stats2) = ws.scan_with_stats(false);
    let sig2 = structural_signature(&store2);
    assert_eq!(sig1, sig2, "2+2 logic-only change must produce zero graph structural changes");
    assert_eq!(stats1.nodes_written, stats2.nodes_written);
    assert_eq!(stats1.edges_written, stats2.edges_written);
}

// ============================================================================
// 8. Test_ScanOptions_Watch_Flag_Supported
// ============================================================================

#[test]
fn t1_scan_options_watch_flag_supported() {
    let exe = env!("CARGO_BIN_EXE_ce");
    let out = Command::new(exe)
        .args(["scan", "--help"])
        .output()
        .expect("run ce scan --help");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("--watch") && stdout.contains("-w"),
        "`ce scan --help` must advertise `--watch` / `-w`:\n{stdout}"
    );
}

// ============================================================================
// 9. Test_ScanOptions_Init_And_AutoInit_Flags_Supported
// ============================================================================

#[test]
fn t1_scan_options_init_and_auto_init_flags_supported() {
    let ws1 = TempWorkspace::new("cli_init");
    ws1.write("src/app.ts", "export const x = 1;\n");
    let exe = env!("CARGO_BIN_EXE_ce");

    let out1 = Command::new(exe)
        .arg("scan")
        .arg(&ws1.root)
        .arg("--init")
        .arg("--output")
        .arg(&ws1.db)
        .output()
        .expect("run ce scan --init");
    assert!(
        out1.status.success(),
        "ce scan --init failed: {}",
        String::from_utf8_lossy(&out1.stderr)
    );

    let ws2 = TempWorkspace::new("cli_auto_init");
    ws2.write("src/app.ts", "export const y = 2;\n");
    let out2 = Command::new(exe)
        .arg("index")
        .arg(&ws2.root)
        .arg("--auto-init")
        .arg("--output")
        .arg(&ws2.db)
        .output()
        .expect("run ce index --auto-init");
    assert!(
        out2.status.success(),
        "ce index --auto-init failed: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
}

// ============================================================================
// 10. Test_GateOptions_Init_Scan_Clear_Flags_Supported
// ============================================================================

#[test]
fn t1_gate_options_init_scan_clear_flags_supported() {
    let exe = env!("CARGO_BIN_EXE_ce");
    let gate_help = Command::new(exe)
        .args(["gate", "--help"])
        .output()
        .expect("ce gate --help");
    assert!(gate_help.status.success());
    let gate_stdout = String::from_utf8_lossy(&gate_help.stdout);
    assert!(
        gate_stdout.contains("init") && gate_stdout.contains("check"),
        "`ce gate --help` must support `init` and `check`:\n{gate_stdout}"
    );

    let check_help = Command::new(exe)
        .args(["gate", "check", "--help"])
        .output()
        .expect("ce gate check --help");
    assert!(check_help.status.success());
    let check_stdout = String::from_utf8_lossy(&check_help.stdout);
    assert!(
        check_stdout.contains("--init")
            && check_stdout.contains("--scan")
            && check_stdout.contains("--clear"),
        "`ce gate check` must support --init, --scan, --clear flags:\n{check_stdout}"
    );
}

// ============================================================================
// 11. Test_TypeScript_NewlineInsertion_ZeroStructuralChanges
// ============================================================================

#[test]
fn t1_typescript_newline_insertion_zero_structural_changes() {
    let ws = TempWorkspace::new("ts_newline");
    ws.write("package.json", r#"{"name": "ts-newline"}"#);
    ws.write(
        "response.ts",
        "export class GetZoneMarginResponse {\n    id: string;\n    name: string;\n    calculate() {\n        const a = 1;\n        const b = 2;\n        return a + b;\n    }\n}\n",
    );

    let (store1, stats1) = ws.scan_with_stats(true);
    let sig1 = structural_signature(&store1);
    drop(store1);

    ws.write(
        "response.ts",
        "export class GetZoneMarginResponse {\n    id: string;\n    name: string;\n    calculate() {\n        const a = 1;\n\n        const b = 2;\n        return a + b;\n    }\n}\n",
    );

    let (store2, stats2) = ws.scan_with_stats(false);
    let sig2 = structural_signature(&store2);
    assert_eq!(sig1, sig2, "inserting newline must produce zero structural changes");
    assert_eq!(stats1.nodes_written, stats2.nodes_written);
    assert_eq!(stats1.edges_written, stats2.edges_written);
}

// ============================================================================
// 12. Test_Sqlite_Persists_AstSnapshot_And_SeparateProcessIncrementalScan_PreservesGraph_OnNewline
// ============================================================================

#[test]
fn t1_sqlite_persists_file_registry_and_separate_scan_preserves_graph_on_newline() {
    let ws = TempWorkspace::new("sqlite_inc");
    ws.write("package.json", r#"{"name": "test-app"}"#);
    ws.write(
        "src/calculator.ts",
        "export class Calculator {\n    compute(x: number): number {\n        const a = 1;\n        return x + a;\n    }\n}\n",
    );

    // Phase 1: Initial scan
    let (_store1, stats1) = ws.scan_with_stats(false);
    let reg1 = IndexedGraphWriter::load_file_registry(&ws.db)
        .expect("load reg1")
        .expect("reg1 present");
    let entry1 = reg1
        .files
        .get("src/calculator.ts")
        .expect("src/calculator.ts in file_registry");
    assert!(!entry1.content_hash.is_empty());

    // Phase 2: Insert newline
    std::thread::sleep(std::time::Duration::from_millis(25));
    ws.write(
        "src/calculator.ts",
        "export class Calculator {\n    compute(x: number): number {\n        const a = 1;\n\n        return x + a;\n    }\n}\n",
    );

    // Phase 3: Fresh scan detects change and preserves graph node count
    let (_store2, stats2) = ws.scan_with_stats(false);
    assert!(!stats2.was_noop_fast_path, "newline edit must trigger re-index");
    assert_eq!(
        stats2.nodes_written, stats1.nodes_written,
        "graph nodes count must be preserved on newline edit"
    );

    // Subsequent scan with no edits must hit no-op fast path
    let (_store3, stats3) = ws.scan_with_stats(false);
    assert!(stats3.was_noop_fast_path);

    let reg2 = IndexedGraphWriter::load_file_registry(&ws.db)
        .expect("load reg2")
        .expect("reg2 present");
    let entry2 = reg2
        .files
        .get("src/calculator.ts")
        .expect("src/calculator.ts in reg2");
    assert_ne!(entry2.content_hash, entry1.content_hash);
}

// ============================================================================
// 13. Test_IncrementalIndexing_CatchClauseEdit_ReindexesAndRemovesStaleNode
// ============================================================================

#[test]
fn t1_incremental_indexing_catch_clause_edit_reindexes_and_removes_stale_node() {
    let ws = TempWorkspace::new("inc_catch");
    ws.write("package.json", r#"{"name": "test-app"}"#);
    ws.write(
        "src/fallback.ts",
        "export function loadValue(): string | null {\n    try {\n        return \"ok\";\n    } catch {\n    }\n    return null;\n}\n",
    );

    // Phase 1: Empty catch without comment
    {
        let (store1, _) = ws.scan_with_stats(false);
        let rows = query_rows(
            &store1,
            "MATCH (c:Scope) WHERE c.kind = 'catch' RETURN c.id, c.is_empty, c.has_comment, c.statement_count",
        );
        assert_eq!(rows.len(), 1, "expected 1 catch Scope; got {rows:?}");
        assert!(bool_cell(&rows[0][1]), "expected is_empty=true; got {:?}", rows[0]);
        assert!(!bool_cell(&rows[0][2]), "expected has_comment=false; got {:?}", rows[0]);
    }

    // Phase 2: Add explanatory comment AND shift catch down by 1 line
    std::thread::sleep(std::time::Duration::from_millis(25));
    ws.write(
        "src/fallback.ts",
        "export function loadValue(): string | null {\n    const fallback = null;\n    try {\n        return \"ok\";\n    } catch {\n        // Intentional fallback\n    }\n    return fallback;\n}\n",
    );

    {
        let (store2, stats2) = ws.scan_with_stats(false);
        assert!(!stats2.was_noop_fast_path);
        let rows = query_rows(
            &store2,
            "MATCH (c:Scope) WHERE c.kind = 'catch' RETURN c.id, c.is_empty, c.has_comment, c.statement_count",
        );
        assert_eq!(rows.len(), 1, "stale catch Scope must be purged; got {rows:?}");
        assert!(bool_cell(&rows[0][1]), "expected is_empty=true; got {:?}", rows[0]);
        assert!(bool_cell(&rows[0][2]), "expected has_comment=true; got {:?}", rows[0]);
    }

    // Phase 3: Add non-call statement inside catch
    std::thread::sleep(std::time::Duration::from_millis(25));
    ws.write(
        "src/fallback.ts",
        "export function loadValue(): string | null {\n    const fallback = null;\n    try {\n        return \"ok\";\n    } catch {\n        return fallback;\n    }\n}\n",
    );

    {
        let (store3, stats3) = ws.scan_with_stats(false);
        assert!(!stats3.was_noop_fast_path);
        let rows = query_rows(
            &store3,
            "MATCH (c:Scope) WHERE c.kind = 'catch' RETURN c.id, c.is_empty, c.has_comment, c.statement_count",
        );
        assert_eq!(rows.len(), 1, "must not leave duplicate catch Scope; got {rows:?}");
        assert!(!bool_cell(&rows[0][1]), "expected is_empty=false; got {:?}", rows[0]);
        assert!(i64_cell(&rows[0][3]) > 0, "expected statement_count > 0; got {:?}", rows[0]);
    }
}

// ============================================================================
// 14. Test_TypeScriptFileParser_ExtractsDirectives
// ============================================================================

#[test]
fn t1_typescript_file_parser_extracts_directives() {
    let ws = TempWorkspace::new("ts_directives");
    ws.write("package.json", r#"{"name": "next-directive-test"}"#);
    ws.write(
        "src/cookies.ts",
        "'use server';\nexport async function setAction(name: string) {\n    return name;\n}\n",
    );
    ws.write(
        "src/clientBanner.tsx",
        "'use client';\nexport function Banner() {\n    return <div />;\n}\n",
    );

    let (store, _) = ws.scan_with_stats(false);
    let server_paths = query_strings(
        &store,
        "MATCH (f:File) WHERE f.directive = 'use server' RETURN f.path",
    );
    assert_eq!(
        server_paths,
        vec!["src/cookies.ts".to_owned()],
        "expected src/cookies.ts with directive = 'use server'; got {server_paths:?}"
    );

    let client_paths = query_strings(
        &store,
        "MATCH (f:File) WHERE f.directive = 'use client' RETURN f.path",
    );
    assert_eq!(
        client_paths,
        vec!["src/clientBanner.tsx".to_owned()],
        "expected src/clientBanner.tsx with directive = 'use client'; got {client_paths:?}"
    );
}
