//! Tier-5 UAST completion, call-site execution context, and dataflow analysis tests
//! ported from `code-explorer-cs/cli/tests/CodeExplorer.Tests/UastCompletionAndFlowAnalysisTests.cs` (14 tests).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_sdk::{ParseContext, ParserRegistry};
use ce_storage::GraphStore;
use ce_uast::{ControlFlowKind, NodeId, NodePayload, TypeRefKind, UastArena};

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&GoPlatform);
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
        let base = std::env::temp_dir().join(format!(
            "ce2_t5_uast_flow_{tag}_{}_{}",
            std::process::id(),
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

fn parse_uast(rel_path: &str, src: &str) -> (UastArena, NodeId) {
    let parser = ENV
        .parsers
        .get_for_path(rel_path)
        .unwrap_or_else(|| panic!("no parser for {rel_path}"));
    let ctx = ParseContext::new(rel_path, src).with_registry(&ENV.parsers);
    parser
        .parse_to_uast(&ctx)
        .unwrap_or_else(|e| panic!("parse_to_uast failed for {rel_path}: {e}"))
}

fn find_nodes<'a>(
    arena: &'a UastArena,
    root: NodeId,
    mut pred: impl FnMut(&'a NodePayload) -> bool,
) -> Vec<(NodeId, &'a NodePayload)> {
    let mut out = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && pred(&n.payload)
        {
            out.push((id, &n.payload));
        }
        true
    });
    out
}

fn query_rows(store: &GraphStore, cypher: &str) -> Vec<Vec<serde_json::Value>> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
}

fn bool_cell(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_i64().unwrap_or(0) != 0,
        serde_json::Value::String(s) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    }
}

// ============================================================================
// 1. Uast_FunctionDecl_PopulatesParametersAndBody
// ============================================================================
#[test]
fn uast_function_decl_populates_parameters_and_body() {
    let code = r#"
function calculate(a: number, b: string): void {
    const x = a + 1;
    return;
}
"#;
    let (arena, root) = parse_uast("calc.ts", code);
    let fns = find_nodes(&arena, root, |p| {
        matches!(p, NodePayload::FunctionDeclaration { name, .. } if name.as_trimmed(code) == "calculate")
    });
    assert_eq!(fns.len(), 1, "expected calculate FunctionDeclaration");
    let (_, NodePayload::FunctionDeclaration {
        parameters, body, ..
    }) = fns[0]
    else {
        unreachable!();
    };
    let param_ids = arena.children_of(*parameters);
    let mut param_names = Vec::new();
    for &pid in param_ids {
        if let Some(pn) = arena.get(pid)
            && let NodePayload::ParameterDeclaration { name, .. } = &pn.payload
        {
            param_names.push(name.as_trimmed(code));
        }
    }
    assert_eq!(param_names, vec!["a", "b"]);
    let body_id = body.expect("function body must be populated");
    let body_node = arena.get(body_id).expect("body node");
    match &body_node.payload {
        NodePayload::BlockStatement { statements, .. } => {
            assert!(
                !arena.children_of(*statements).is_empty(),
                "body must have at least 1 statement"
            );
        }
        other => panic!("expected BlockStatement body, got {other:?}"),
    }
}

// ============================================================================
// 2. Uast_CallExpr_PopulatesArguments
// ============================================================================
#[test]
fn uast_call_expr_populates_arguments() {
    let code = r#"
function run() {
    doWork(123, "hello");
}
"#;
    let (arena, root) = parse_uast("run.ts", code);
    let calls = find_nodes(&arena, root, |p| {
        matches!(p, NodePayload::CallExpression { method, .. } if method.as_trimmed(code) == "doWork")
    });
    assert_eq!(calls.len(), 1, "expected doWork CallExpression");
    let (_, NodePayload::CallExpression { arguments, .. }) = calls[0] else {
        unreachable!();
    };
    let arg_ids = arena.children_of(*arguments);
    assert_eq!(arg_ids.len(), 2, "expected 2 call arguments");
    for &aid in arg_ids {
        let an = arena.get(aid).expect("arg node");
        match &an.payload {
            NodePayload::Argument { expression, .. } => {
                assert!(expression.is_some(), "argument expression must be populated");
            }
            _ => {}
        }
    }
}

// ============================================================================
// 3. Uast_IfAndLoop_PopulatesConditionsAndBodies
// ============================================================================
#[test]
fn uast_if_and_loop_populates_conditions_and_bodies() {
    let code = r#"
function check(arr: number[]) {
    if (arr.length > 0) {
        for (let i = 0; i < arr.length; i++) {
            console.log(arr[i]);
        }
    }
}
"#;
    let (arena, root) = parse_uast("check.ts", code);
    let ifs = find_nodes(&arena, root, |p| {
        matches!(p, NodePayload::ControlFlowStatement { kind: ControlFlowKind::If, .. })
    });
    let loops = find_nodes(&arena, root, |p| {
        matches!(p, NodePayload::ControlFlowStatement { kind: ControlFlowKind::Loop, .. })
    });
    assert!(!ifs.is_empty(), "expected If ControlFlowStatement");
    let (_, NodePayload::ControlFlowStatement { condition, body, .. }) = ifs[0] else {
        unreachable!();
    };
    assert!(condition.is_some(), "if condition must be populated");
    assert!(body.is_some(), "if body must be populated");

    assert!(!loops.is_empty(), "expected Loop ControlFlowStatement");
    let (_, NodePayload::ControlFlowStatement { condition, body, .. }) = loops[0] else {
        unreachable!();
    };
    assert!(condition.is_some(), "loop condition must be populated");
    assert!(body.is_some(), "loop body must be populated");
}

// ============================================================================
// 4. CallSiteContextExtractor_DetectsLoopAndConditional
// ============================================================================
#[test]
fn call_site_context_extractor_detects_loop_and_conditional() {
    let ws = TempWorkspace::new("ctx_loop_cond");
    ws.write("package.json", r#"{"name": "ctx-app"}"#);
    ws.write(
        "test.ts",
        r#"
function fetch(x: string) {}
function log(e: any) {}
function processItems(items: string[]) {
    for (let i = 0; i < items.length; i++) {
        if (items[i] !== "") {
            try {
                fetch(items[i]);
            } catch (e) {
                log(e);
            }
        }
    }
}
"#,
    );
    let store = ws.scan();

    let fetch_rows = query_rows(
        &store,
        "MATCH (caller:Function {name: 'processItems'})-[r:CALLS]->(callee:Function {name: 'fetch'}) \
         RETURN r.in_loop AS in_loop, r.is_conditional AS is_cond, r.in_try AS in_try, r.loop_depth AS depth",
    );
    assert_eq!(fetch_rows.len(), 1, "expected CALLS edge processItems -> fetch");
    assert!(bool_cell(&fetch_rows[0][0]), "fetch call must have in_loop=true, got {:?}", fetch_rows[0][0]);
    assert!(bool_cell(&fetch_rows[0][1]), "fetch call must have is_conditional=true, got {:?}", fetch_rows[0][1]);
    assert!(bool_cell(&fetch_rows[0][2]), "fetch call must have in_try=true, got {:?}", fetch_rows[0][2]);
    assert_eq!(fetch_rows[0][3], serde_json::json!(1), "fetch call must have loop_depth=1");

    let log_rows = query_rows(
        &store,
        "MATCH (caller:Function {name: 'processItems'})-[r:CALLS]->(callee:Function {name: 'log'}) \
         RETURN r.in_catch AS in_catch",
    );
    assert_eq!(log_rows.len(), 1, "expected CALLS edge processItems -> log");
    assert!(bool_cell(&log_rows[0][0]), "log call must have in_catch=true, got {:?}", log_rows[0][0]);
}

// ============================================================================
// 5. FunctionDataflowAnalyzer_TracesArgFlowAndReturn
// ============================================================================
#[test]
fn function_dataflow_analyzer_traces_arg_flow_and_return() {
    let ws = TempWorkspace::new("df_forward");
    ws.write("package.json", r#"{"name": "df-app"}"#);
    ws.write(
        "forward.ts",
        r#"
function doLookup(id: string, tenantId: string) {}
function forward(userId: string, tenantId: string) {
    const id = userId;
    doLookup(id, tenantId);
    return id;
}
"#,
    );
    let store = ws.scan();

    let fn_rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'forward'}) RETURN f.df_summary AS df_summary, f.df_return AS df_return",
    );
    assert_eq!(fn_rows.len(), 1);
    let df_summary = fn_rows[0][0].as_str().unwrap_or("");
    let df_return = fn_rows[0][1].as_str().unwrap_or("");
    assert!(df_summary.contains("ret:p0"), "expected ret:p0 in df_summary, got: {df_summary}");
    assert!(df_return.contains("p0"), "expected p0 in df_return, got: {df_return}");

    let call_rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'forward'})-[r:CALLS]->(c:Function {name: 'doLookup'}) RETURN r.arg_flow AS arg_flow",
    );
    assert_eq!(call_rows.len(), 1);
    let arg_flow = call_rows[0][0].as_str().unwrap_or("");
    assert!(arg_flow.contains("0<-p0"), "expected 0<-p0 in arg_flow, got: {arg_flow}");
    assert!(arg_flow.contains("1<-p1"), "expected 1<-p1 in arg_flow, got: {arg_flow}");
}

// ============================================================================
// 6. Uast_CSharp_PopulatesDeclarationsStatementsAndFlow
// ============================================================================
#[test]
fn uast_csharp_populates_declarations_statements_and_flow() {
    let ws = TempWorkspace::new("cs_flow");
    ws.write(
        "OrderApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "OrderService.cs",
        r#"
public class OrderService
{
    private string _repo;
    private void Dispatch(string id) {}

    public string ProcessOrder(string orderId, string customerId)
    {
        this._repo = orderId;
        lock (this)
        {
            while (orderId.Length > 0)
            {
                Dispatch(orderId);
                break;
            }
        }
        return orderId;
    }
}
"#,
    );
    let store = ws.scan();

    let fn_rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'ProcessOrder'}) RETURN f.df_summary AS df_summary, f.df_return AS df_return, f.df_writes AS df_writes",
    );
    assert_eq!(fn_rows.len(), 1);
    let df_writes = fn_rows[0][2].as_str().unwrap_or("");
    let df_return = fn_rows[0][1].as_str().unwrap_or("");
    assert!(df_writes.contains("_repo<-p0"), "expected _repo<-p0 in df_writes, got: {df_writes}");
    assert_eq!(df_return, "p0");

    let call_rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'ProcessOrder'})-[r:CALLS]->(c:Function {name: 'Dispatch'}) \
         RETURN r.in_lock AS in_lock, r.in_loop AS in_loop, r.arg_flow AS arg_flow",
    );
    assert_eq!(call_rows.len(), 1);
    assert!(bool_cell(&call_rows[0][0]), "Dispatch must have in_lock=true, got {:?}", call_rows[0][0]);
    assert!(bool_cell(&call_rows[0][1]), "Dispatch must have in_loop=true, got {:?}", call_rows[0][1]);
    assert!(
        call_rows[0][2].as_str().unwrap_or("").contains("0<-p0"),
        "Dispatch must have 0<-p0 in arg_flow"
    );
}

// ============================================================================
// 7. Uast_Python_DataflowSummary_SelfWritesAndReturn
// ============================================================================
#[test]
fn uast_python_dataflow_summary_self_writes_and_return() {
    let ws = TempWorkspace::new("py_flow");
    ws.write("pyproject.toml", "[project]\nname = \"py-flow\"\nversion = \"0.1.0\"\n");
    ws.write(
        "user_service.py",
        r#"
def notify(uid):
    pass

class UserService:
    def save(self, user_id):
        self._cached = user_id
        notify(user_id)
        return user_id
"#,
    );
    let store = ws.scan();

    let fn_rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'save'}) RETURN f.df_writes AS df_writes, f.df_return AS df_return",
    );
    assert_eq!(fn_rows.len(), 1);
    assert!(
        fn_rows[0][0].as_str().unwrap_or("").contains("_cached"),
        "expected _cached in df_writes"
    );
    assert!(
        !fn_rows[0][1].as_str().unwrap_or("").is_empty(),
        "expected non-empty df_return for save"
    );
}

// ============================================================================
// 8. Uast_Go_CallExecutionFlags_InLoop
// ============================================================================
#[test]
fn uast_go_call_execution_flags_in_loop() {
    let ws = TempWorkspace::new("go_loop");
    ws.write("go.mod", "module example.com/goloop\n\ngo 1.22\n");
    ws.write(
        "main.go",
        r#"
package main

func send(s string) {}

func Process(items []string) {
    for i := 0; i < len(items); i++ {
        send(items[i])
    }
}
"#,
    );
    let store = ws.scan();

    let rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'Process'})-[r:CALLS]->(c:Function {name: 'send'}) RETURN r.in_loop AS in_loop",
    );
    assert_eq!(rows.len(), 1);
    assert!(bool_cell(&rows[0][0]), "send call inside Go for loop must have in_loop=true, got {:?}", rows[0][0]);
}

// ============================================================================
// 9. Uast_Java_CallExecutionFlags_InTryAndCatch
// ============================================================================
#[test]
fn uast_java_call_execution_flags_in_try_and_catch() {
    let ws = TempWorkspace::new("java_try");
    ws.write("pom.xml", "<project><modelVersion>4.0.0</modelVersion><groupId>com.acme</groupId><artifactId>demo</artifactId><version>1.0</version></project>");
    ws.write(
        "src/main/java/Handler.java",
        r#"
class Handler {
    void handle(String msg) {}
    void log(Exception e) {}
    void execute(String msg) {
        try {
            handle(msg);
        } catch (Exception e) {
            log(e);
        }
    }
}
"#,
    );
    let store = ws.scan();

    let handle_rows = query_rows(
        &store,
        "MATCH (:Function {name: 'execute'})-[r:CALLS]->(:Function {name: 'handle'}) RETURN r.in_try AS in_try",
    );
    assert_eq!(handle_rows.len(), 1);
    assert!(bool_cell(&handle_rows[0][0]), "handle must have in_try=true, got {:?}", handle_rows[0][0]);

    let log_rows = query_rows(
        &store,
        "MATCH (:Function {name: 'execute'})-[r:CALLS]->(:Function {name: 'log'}) RETURN r.in_catch AS in_catch",
    );
    assert_eq!(log_rows.len(), 1);
    assert!(bool_cell(&log_rows[0][0]), "log must have in_catch=true, got {:?}", log_rows[0][0]);
}

// ============================================================================
// 10. FunctionDataflowSummary_ToCompactString_FormatsExpectedFormat
// ============================================================================
#[test]
fn function_dataflow_summary_compact_format() {
    let ws = TempWorkspace::new("df_compact");
    ws.write(
        "OrderApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Service.cs",
        r#"
public class Worker
{
    private string _state;
    private void DoWork(string id) {}
    public string Run(string a, string b)
    {
        this._state = b;
        DoWork(a);
        return a;
    }
}
"#,
    );
    let store = ws.scan();

    let rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'Run'}) RETURN f.df_summary AS df_summary",
    );
    assert_eq!(rows.len(), 1);
    let compact = rows[0][0].as_str().unwrap_or("");
    assert!(compact.contains("ret:p0"), "expected ret:p0 in df_summary, got: {compact}");
    assert!(compact.contains("writes:_state<-p1"), "expected writes:_state<-p1 in df_summary, got: {compact}");
    assert!(compact.contains("calls:DoWork:"), "expected calls:DoWork: in df_summary, got: {compact}");
}

// ============================================================================
// 11. EvidenceProvenanceHelper_BuildCallSiteExtensions_SerializesContextAndArgFlow
// ============================================================================
#[test]
fn evidence_provenance_call_site_extensions_serialize_context_and_arg_flow() {
    let ws = TempWorkspace::new("ev_prov");
    ws.write(
        "App.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "Svc.cs",
        r#"
using System.Threading.Tasks;
public class Svc
{
    private async Task DoWorkAsync(string x) { await Task.CompletedTask; }
    public async Task RunAsync(string item)
    {
        for (int i = 0; i < 2; i++)
        {
            if (item != null)
            {
                try
                {
                    lock (this)
                    {
                        await DoWorkAsync(item);
                    }
                }
                catch {}
            }
        }
    }
}
"#,
    );
    let store = ws.scan();

    let rows = query_rows(
        &store,
        "MATCH (:Function {name: 'RunAsync'})-[r:CALLS]->(:Function {name: 'DoWorkAsync'}) \
         RETURN r.in_loop AS in_loop, r.is_conditional AS is_cond, r.in_try AS in_try, \
                r.in_lock AS in_lock, r.is_awaited AS is_awaited, r.arg_flow AS arg_flow",
    );
    assert_eq!(rows.len(), 1);
    assert!(bool_cell(&rows[0][0]), "in_loop, got {:?}", rows[0][0]);
    assert!(bool_cell(&rows[0][1]), "is_conditional, got {:?}", rows[0][1]);
    assert!(bool_cell(&rows[0][2]), "in_try, got {:?}", rows[0][2]);
    assert!(bool_cell(&rows[0][3]), "in_lock, got {:?}", rows[0][3]);
    assert!(bool_cell(&rows[0][4]), "is_awaited, got {:?}", rows[0][4]);
    assert!(
        rows[0][5].as_str().unwrap_or("").contains("0<-p0"),
        "arg_flow must contain 0<-p0"
    );
}

// ============================================================================
// 12. Uast_CompletePopulation_ParametersLambdasIndexTernaryAndCollections
// ============================================================================
#[test]
fn uast_complete_population_parameters_lambdas_index_ternary_and_collections() {
    let ts_code = r#"
import { Injectable } from '@nestjs/common';

@Injectable({ scope: 'DEFAULT' })
export class BillingService {
    private readonly rate: number = 10;

    public compute(items: string[], fallback: string = 'none'): string {
        const mapper = async (x: string) => x;
        const first = items[0];
        const chosen = items.length > 0 ? first : fallback;
        try {
            sendPayload({ item: chosen }, [first]);
        } catch (err: Error) {
            logError(err);
        }
        return chosen;
    }
}
"#;
    let (arena, root) = parse_uast("billing.ts", ts_code);

    // 1. ImportDeclaration
    let imports = find_nodes(&arena, root, |p| {
        matches!(p, NodePayload::ImportDeclaration { is_reexport: false, .. })
    });
    assert!(!imports.is_empty(), "expected ImportDeclaration");
    if let NodePayload::ImportDeclaration { source, .. } = imports[0].1 {
        assert_eq!(source.as_trimmed(ts_code).trim_matches(['\'', '"']), "@nestjs/common");
    }

    // 2. Annotation with CollectionExpression argument
    let anns = find_nodes(&arena, root, |p| matches!(p, NodePayload::Annotation { .. }));
    assert!(!anns.is_empty(), "expected Annotation");
    let (_, NodePayload::Annotation { arguments, .. }) = anns[0] else {
        unreachable!();
    };
    let ann_args = arena.children_of(*arguments);
    assert_eq!(ann_args.len(), 1, "expected 1 annotation argument");

    // 3. MemberDeclaration with MemberType
    let members = find_nodes(&arena, root, |p| {
        matches!(p, NodePayload::MemberDeclaration { name, .. } if name.as_trimmed(ts_code) == "rate")
    });
    assert_eq!(members.len(), 1);
    let (_, NodePayload::MemberDeclaration { type_ref, .. }) = members[0] else {
        unreachable!();
    };
    let tr = arena.get(type_ref.expect("member type_ref")).expect("type_ref node");
    match &tr.payload {
        NodePayload::TypeReference { name, .. } => assert_eq!(name.as_trimmed(ts_code), "number"),
        other => panic!("expected TypeReference, got {other:?}"),
    }

    // 4. FunctionDeclaration ParameterType & DefaultValue
    let fns = find_nodes(&arena, root, |p| {
        matches!(p, NodePayload::FunctionDeclaration { name, .. } if name.as_trimmed(ts_code) == "compute")
    });
    assert_eq!(fns.len(), 1);
    let (_, NodePayload::FunctionDeclaration { parameters, .. }) = fns[0] else {
        unreachable!();
    };
    let params = arena.children_of(*parameters);
    assert_eq!(params.len(), 2);
    if let NodePayload::ParameterDeclaration { type_ref, .. } = &arena.get(params[0]).expect("p0").payload {
        let p0_tr = arena.get(type_ref.expect("p0 type")).expect("p0 type node");
        match &p0_tr.payload {
            NodePayload::TypeReference { kind, .. } => assert_eq!(*kind, TypeRefKind::Array),
            other => panic!("expected Array TypeReference, got {other:?}"),
        }
    }
    if let NodePayload::ParameterDeclaration { type_ref, default_value, .. } = &arena.get(params[1]).expect("p1").payload {
        let p1_tr = arena.get(type_ref.expect("p1 type")).expect("p1 type node");
        match &p1_tr.payload {
            NodePayload::TypeReference { name, .. } => assert_eq!(name.as_trimmed(ts_code), "string"),
            other => panic!("expected string TypeReference, got {other:?}"),
        }
        assert!(default_value.is_some(), "p1 default_value must be populated");
    }

    // 5. LambdaExpression
    let lambdas = find_nodes(&arena, root, |p| matches!(p, NodePayload::LambdaExpression { .. }));
    assert!(!lambdas.is_empty(), "expected LambdaExpression");
    let (_, NodePayload::LambdaExpression { is_async, parameters, body, .. }) = lambdas[0] else {
        unreachable!();
    };
    assert!(*is_async, "lambda must be async");
    assert_eq!(arena.children_of(*parameters).len(), 1);
    assert!(body.is_some());

    // 6. IndexExpression
    let indices = find_nodes(&arena, root, |p| matches!(p, NodePayload::IndexExpression { .. }));
    assert!(!indices.is_empty(), "expected IndexExpression");

    // 7. ConditionalExpression
    let conds = find_nodes(&arena, root, |p| matches!(p, NodePayload::ConditionalExpression { .. }));
    assert!(!conds.is_empty(), "expected ConditionalExpression");
    let (_, NodePayload::ConditionalExpression { condition, consequence, alternative }) = conds[0] else {
        unreachable!();
    };
    assert!(condition.is_some() && consequence.is_some() && alternative.is_some());

    // 8. CatchClause
    let catches = find_nodes(&arena, root, |p| matches!(p, NodePayload::CatchClause { .. }));
    assert!(!catches.is_empty(), "expected CatchClause");
}

// ============================================================================
// 13. Layer3_EnrichesFunctionNodeAndReferencesWithDataflowAndContext
// ============================================================================
#[test]
fn layer3_enriches_function_node_and_references_with_dataflow_and_context() {
    let ws = TempWorkspace::new("l3_enrich");
    ws.write(
        "Pay.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "PaymentHandler.cs",
        r#"
public class PaymentHandler
{
    private string _status;
    private void Dispatch(string id) {}

    public string Handle(string orderId, string amount)
    {
        this._status = orderId;
        while (amount.Length > 0)
        {
            Dispatch(orderId);
            break;
        }
        return orderId;
    }
}
"#,
    );
    let store = ws.scan();

    let fn_rows = query_rows(
        &store,
        "MATCH (f:Function {name: 'Handle'}) RETURN f.df_summary AS df_summary, f.df_return AS df_return, f.df_writes AS df_writes",
    );
    assert_eq!(fn_rows.len(), 1);
    assert!(fn_rows[0][0].as_str().unwrap_or("").contains("ret:p0"));
    assert_eq!(fn_rows[0][1].as_str().unwrap_or(""), "p0");
    assert!(fn_rows[0][2].as_str().unwrap_or("").contains("_status<-p0"));

    let call_rows = query_rows(
        &store,
        "MATCH (:Function {name: 'Handle'})-[r:CALLS]->(:Function {name: 'Dispatch'}) RETURN r.in_loop AS in_loop, r.arg_flow AS arg_flow",
    );
    assert_eq!(call_rows.len(), 1);
    assert!(bool_cell(&call_rows[0][0]), "in_loop, got {:?}", call_rows[0][0]);
    assert!(call_rows[0][1].as_str().unwrap_or("").contains("0<-p0"));
}

// ============================================================================
// 14. CallSiteContextExtractor_DetectsParallelBatchAndSerializesRelationshipProperties
// ============================================================================
#[test]
fn call_site_context_extractor_detects_parallel_batch_and_relationship_properties() {
    let ws = TempWorkspace::new("parallel_batch");
    ws.write(
        "Agg.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>"#,
    );
    ws.write(
        "AggregatorService.cs",
        r#"
using System.Threading.Tasks;
public class AggregatorService
{
    private async Task FetchCatalogAsync() { await Task.CompletedTask; }
    private async Task FetchPricingAsync() { await Task.CompletedTask; }
    private async Task FetchInventoryAsync() { await Task.CompletedTask; }
    private async Task FetchShippingAsync() { await Task.CompletedTask; }
    private async Task FetchLoyaltySequentialAsync() { await Task.CompletedTask; }

    public async Task AggregateAsync()
    {
        await Task.WhenAll(FetchCatalogAsync(), FetchPricingAsync());

        var invTask = FetchInventoryAsync();
        var shipTask = FetchShippingAsync();
        await Task.WhenAll(invTask, shipTask);

        await FetchLoyaltySequentialAsync();
    }
}
"#,
    );
    let store = ws.scan();

    let cat_rows = query_rows(
        &store,
        "MATCH (:Function {name: 'AggregateAsync'})-[r:CALLS]->(:Function {name: 'FetchCatalogAsync'}) \
         RETURN r.is_parallel AS is_parallel, r.is_awaited AS is_awaited",
    );
    assert_eq!(cat_rows.len(), 1);
    assert!(bool_cell(&cat_rows[0][0]), "FetchCatalogAsync must have is_parallel=true, got {:?}", cat_rows[0][0]);
    assert!(bool_cell(&cat_rows[0][1]), "FetchCatalogAsync must have is_awaited=true, got {:?}", cat_rows[0][1]);

    let inv_rows = query_rows(
        &store,
        "MATCH (:Function {name: 'AggregateAsync'})-[r:CALLS]->(:Function {name: 'FetchInventoryAsync'}) \
         RETURN r.is_parallel AS is_parallel, r.is_awaited AS is_awaited",
    );
    assert_eq!(inv_rows.len(), 1);
    assert!(bool_cell(&inv_rows[0][0]), "FetchInventoryAsync must have is_parallel=true, got {:?}", inv_rows[0][0]);
    assert!(bool_cell(&inv_rows[0][1]), "FetchInventoryAsync must have is_awaited=true, got {:?}", inv_rows[0][1]);

    let seq_rows = query_rows(
        &store,
        "MATCH (:Function {name: 'AggregateAsync'})-[r:CALLS]->(:Function {name: 'FetchLoyaltySequentialAsync'}) \
         RETURN r.is_parallel AS is_parallel, r.is_awaited AS is_awaited",
    );
    assert_eq!(seq_rows.len(), 1);
    assert!(!bool_cell(&seq_rows[0][0]), "FetchLoyaltySequentialAsync must NOT be parallel, got {:?}", seq_rows[0][0]);
    assert!(bool_cell(&seq_rows[0][1]), "FetchLoyaltySequentialAsync must have is_awaited=true, got {:?}", seq_rows[0][1]);
}
