use std::path::Path;

use ce_gates::{
    parse_violations, FileGateRepository, GateBaseline, GateBaselineEntry, GateCategory,
    GateCheckStatus, GateFingerprintGenerator, GateRatchetSettings, GateSerializer, GateSeverity,
    GateThresholdSettings, GateViolation, InvariantDimension, InvariantScope, RatchetService,
    SemanticGate,
};
use serde_json::json;

fn resolve_monorepo_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

fn sample_gate() -> SemanticGate {
    SemanticGate {
        id: "SIG-TEST-001".to_owned(),
        category: GateCategory::Architectural,
        platform: "agnostic".to_owned(),
        scope: InvariantScope::Method,
        dimension: InvariantDimension::Resources,
        name: "Test Gate".to_owned(),
        severity: GateSeverity::Error,
        description: Some("Test description".to_owned()),
        remediation: None,
        message: None,
        target: None,
        thresholds: None,
        query: "MATCH (n:Function) RETURN n".to_owned(),
        ratchet: GateRatchetSettings::default(),
        parameters: Default::default(),
        source: "Test".to_owned(),
    }
}

#[test]
fn load_all_real_workspace_gates_and_baselines() {
    let ws_buf = resolve_monorepo_root();
    let ws = ws_buf.as_path();
    if !ws.join(".ce").join("gates").is_dir() {
        return;
    }

    let repo = FileGateRepository::new(ws);
    let gates = repo.get_all_gates().expect("load all workspace gates");
    assert!(
        gates.len() >= 11,
        "Expected at least 11 real gates, got {}",
        gates.len()
    );

    let mut baselines_loaded = 0usize;
    for gate in &gates {
        assert!(!gate.id.is_empty());
        assert!(!gate.query.is_empty());

        // Round-trip YAML serialization
        let yaml = GateSerializer::serialize_gate(gate).expect("serialize gate");
        let reparsed =
            GateSerializer::deserialize_gate(&yaml, &gate.source).expect("reparse gate");
        assert_eq!(reparsed.id, gate.id);
        assert_eq!(reparsed.category, gate.category);
        assert_eq!(reparsed.scope, gate.scope);
        assert_eq!(reparsed.dimension, gate.dimension);
        assert_eq!(reparsed.severity, gate.severity);
        assert_eq!(reparsed.query, gate.query);

        if let Some(baseline) = repo.load_baseline(gate).expect("load baseline") {
            baselines_loaded += 1;
            assert_eq!(baseline.gate_id, gate.id);
            let json = GateSerializer::serialize_baseline(&baseline).expect("serialize baseline");
            let reparsed_bl =
                GateSerializer::deserialize_baseline(&json).expect("reparse baseline");
            assert_eq!(reparsed_bl.gate_id, baseline.gate_id);
            assert_eq!(reparsed_bl.entries.len(), baseline.entries.len());
        }
    }

    assert!(
        baselines_loaded >= 1,
        "Expected at least 1 baseline loaded, got {baselines_loaded}"
    );
}

#[test]
fn multi_document_yaml_parsing() {
    let yaml = r#"
id: SIG-ONE
scope: project
dimension: architecture
severity: warn
query: MATCH (n) RETURN n
---
id: SIG-TWO
category: framework
scope: function
dimension: implementation
severity: info
query: MATCH (m) RETURN m
"#;
    let gates = GateSerializer::deserialize_gates(yaml, "multi.yaml").unwrap();
    assert_eq!(gates.len(), 2);
    assert_eq!(gates[0].id, "SIG-ONE");
    assert_eq!(gates[0].scope, InvariantScope::Module);
    assert_eq!(gates[0].dimension, InvariantDimension::Boundaries);
    assert_eq!(gates[0].severity, GateSeverity::Warning);

    assert_eq!(gates[1].id, "SIG-TWO");
    assert_eq!(gates[1].category, GateCategory::Platform);
    assert_eq!(gates[1].scope, InvariantScope::Method);
    assert_eq!(gates[1].dimension, InvariantDimension::Rules);
    assert_eq!(gates[1].severity, GateSeverity::Info);
}

#[test]
fn ratchet_evaluate_and_thresholds() {
    let mut gate = sample_gate();
    gate.thresholds = Some(GateThresholdSettings {
        warning: Some(1),
        error: Some(3),
    });

    let v1 = GateViolation {
        gate_id: gate.id.clone(),
        file: Some("src/a.rs".to_owned()),
        line: 10,
        column: 1,
        symbol: Some("foo".to_owned()),
        target: Some("bar".to_owned()),
        message: Some("msg".to_owned()),
        node_id: None,
        target_node_id: None,
        fingerprint: GateFingerprintGenerator::generate(&gate.id, Some("src/a.rs"), Some("foo"), Some("bar"), 1),
    };
    let v2 = GateViolation {
        fingerprint: GateFingerprintGenerator::generate(&gate.id, Some("src/b.rs"), Some("baz"), Some("qux"), 1),
        file: Some("src/b.rs".to_owned()),
        symbol: Some("baz".to_owned()),
        target: Some("qux".to_owned()),
        ..v1.clone()
    };

    let baseline = GateBaseline {
        gate_id: gate.id.clone(),
        allowed_violations: 1,
        entries: vec![GateBaselineEntry {
            fingerprint: v1.fingerprint.clone(),
            file: v1.file.clone(),
            line: v1.line,
            column: v1.column,
            symbol: v1.symbol.clone(),
            target: v1.target.clone(),
            acknowledged_at: None,
            reason: None,
        }],
    };

    // Only baselined violation -> PassedTolerated
    let ev_tol = RatchetService::evaluate(&gate, std::slice::from_ref(&v1), Some(&baseline));
    assert_eq!(ev_tol.status, GateCheckStatus::PassedTolerated);
    assert_eq!(ev_tol.tolerated_violations.len(), 1);
    assert!(ev_tol.new_violations.is_empty());

    // 1 new violation with warning=1, error=3 -> Warning
    let ev_warn = RatchetService::evaluate(&gate, &[v1.clone(), v2.clone()], Some(&baseline));
    assert_eq!(ev_warn.status, GateCheckStatus::Warning);
    assert_eq!(ev_warn.new_violations.len(), 1);
    assert_eq!(ev_warn.tolerated_violations.len(), 1);

    // Updated baseline preserves existing entry and adds new one
    let updated = RatchetService::create_updated_baseline(&gate, &[v1, v2], Some(&baseline));
    assert_eq!(updated.allowed_violations, 2);
    assert_eq!(updated.entries.len(), 2);
}

#[test]
fn parse_violations_graph_nodes_edges_and_interpolation() {
    let columns = vec!["caller".to_owned(), "r".to_owned(), "callee".to_owned()];
    let rows = vec![vec![
        json!({
            "id": "fn:1",
            "kind": "Function",
            "properties": {
                "name": "SyncMethod",
                "file_path": "cli/src/Core/CodeExplorer.Storage/Foo.cs",
                "start_line": 42,
                "start_col": 5
            }
        }),
        json!({
            "from": "fn:1",
            "to": "fn:2",
            "type": "CALLS",
            "properties": {
                "call_sites": "[\"50:12\", \"63:8\"]"
            }
        }),
        json!({
            "id": "fn:2",
            "kind": "Function",
            "properties": {
                "name": "QueryAsync"
            }
        }),
    ]];

    let violations = parse_violations(
        "SIG-M-R-002",
        &columns,
        &rows,
        Some("Synchronous method '{caller.name}' invokes async method '{callee.name}' at {location} ({missing|fallback})."),
        None,
    );

    assert_eq!(violations.len(), 2);
    assert_eq!(violations[0].line, 50);
    assert_eq!(violations[0].column, 12);
    assert_eq!(violations[1].line, 63);
    assert_eq!(violations[1].column, 8);
    assert_eq!(
        violations[0].message.as_deref(),
        Some("Synchronous method 'SyncMethod' invokes async method 'QueryAsync' at cli/src/Core/CodeExplorer.Storage/Foo.cs:50:12 (fallback).")
    );
    // Occurrence 1 vs occurrence 2 have distinct fingerprints
    assert_ne!(violations[0].fingerprint, violations[1].fingerprint);
}

#[test]
fn starter_catalog_compiles_and_executes_all_builtin_gates() {
    use ce_gates::{GateExecutionEngine, starter_gate_catalog};
    use ce_storage::GraphStore;
    use std::collections::HashSet;

    let catalog = starter_gate_catalog();
    assert!(
        catalog.len() >= 38,
        "Expected full built-in catalog (>= 38 gates), got {}",
        catalog.len()
    );
    for forbidden in [
        "SIG-M-I-001",
        "SIG-M-I-002",
        "SIG-M-I-003",
        "SIG-C-I-001",
        "SIG-C-B-002",
        "SIG-P-B-001",
        "SIG-P-B-002",
        "SIG-P-B-004",
        "SIG-P-B-005",
        "SIG-O-B-001",
        "SIG-O-B-002",
        "SIG-S-C-001",
        "SIG-S-B-001",
        "SIG-D-B-001",
    ] {
        assert!(
            !catalog.iter().any(|g| g.id.eq_ignore_ascii_case(forbidden)),
            "CE-internal, duplicate, or customer-hardcoded gate '{forbidden}' must not ship in starter_gates.yaml"
        );
    }

    let mut seen_ids = HashSet::new();
    for gate in &catalog {
        assert!(!gate.id.trim().is_empty(), "Empty gate ID in starter catalog");
        assert!(!gate.name.trim().is_empty(), "Empty gate name for {}", gate.id);
        assert!(
            seen_ids.insert(gate.id.to_ascii_lowercase()),
            "Duplicate gate ID in starter catalog: {}",
            gate.id
        );
    }

    let store = GraphStore::open_in_memory().expect("open in-memory GraphStore");
    let engine = GateExecutionEngine::new(&store, Path::new("."));
    let mut errors = Vec::new();
    for gate in &catalog {
        let res = engine.check_gate(gate);
        if res.status == GateCheckStatus::Error {
            errors.push(format!(
                "{} ({}): {}",
                gate.id,
                gate.name,
                res.error_message.unwrap_or_else(|| "unknown".to_owned())
            ));
        }
    }

    assert!(
        errors.is_empty(),
        "Built-in starter gates failed Cypher compilation/execution:\n{}",
        errors.join("\n")
    );
}

#[test]
fn parse_violations_strips_overload_suffixes_on_compact_fn_ty_and_ws_ty_urns() {
    let rows = vec![
        vec![json!({
            "id": "fn:e478c661ddc88ceb:Calc.Add#2",
            "kind": "Function",
            "properties": {}
        })],
        vec![json!({
            "id": "ty:e7ba674db4b4045c:Calc#3",
            "kind": "Type",
            "properties": {}
        })],
        vec![json!({
            "id": "ws:ty:src/Calc.cs:Type:Calc#3",
            "kind": "Type",
            "properties": {}
        })],
    ];
    let violations = parse_violations("SIG-URN-OVERLOAD", &["n".to_owned()], &rows, None, None);
    assert_eq!(violations.len(), 3);
    assert_eq!(violations[0].symbol.as_deref(), Some("Calc.Add"));
    assert_eq!(violations[1].symbol.as_deref(), Some("Calc"));
    assert_eq!(violations[2].file.as_deref(), Some("src/Calc.cs"));
    assert_eq!(violations[2].symbol.as_deref(), Some("Calc"));
}

#[test]
fn parse_violations_interpolates_scope_line_fallback_and_zero_default_depth() {
    let scope_rows = vec![vec![
        json!({
            "id": "fn:src/app.ts:loadAll",
            "kind": "Function",
            "properties": { "name": "loadAll", "file_path": "src/app.ts", "start_line": 10 }
        }),
        json!({
            "id": "sc:src/app.ts:14",
            "kind": "Scope",
            "properties": { "start_line": 14, "end_line": 22, "loop_depth": 1, "await_count": 2 }
        }),
    ]];
    let v_scope = parse_violations(
        "SIG-SCOPE-001",
        &["fn".to_owned(), "s".to_owned()],
        &scope_rows,
        Some("Function '{fn.name}' executes {s.await_count} sequential await(s) inside a loop at line {s.line}"),
        Some("loop@{s.line} (depth={s.loop_depth}, awaits={s.await_count})"),
    );
    assert_eq!(v_scope.len(), 1);
    let scope_msg = v_scope[0].message.as_deref().unwrap_or("");
    assert!(
        scope_msg.contains("at line 14"),
        "expected s.line -> start_line fallback, got: {scope_msg}"
    );
    assert_eq!(
        v_scope[0].target.as_deref(),
        Some("loop@14 (depth=1, awaits=2)")
    );

    let loop_rows = vec![vec![
        json!({
            "id": "fn:src/app.ts:outer",
            "kind": "Function",
            "properties": { "name": "outer", "file_path": "src/app.ts", "start_line": 1 }
        }),
        json!({
            "id": "fn:src/app.ts:inner",
            "kind": "Function",
            "properties": { "name": "inner", "file_path": "src/app.ts", "start_line": 20 }
        }),
    ]];
    let v_loop = parse_violations(
        "SIG-M-R-004",
        &["caller".to_owned(), "callee".to_owned()],
        &loop_rows,
        Some("Call '{caller.name}' -> '{callee.name}' (transitive_loop_depth = {callee.transitive_loop_depth|0})"),
        None,
    );
    assert_eq!(v_loop.len(), 1);
    let loop_msg = v_loop[0].message.as_deref().unwrap_or("");
    assert!(
        loop_msg.contains("transitive_loop_depth = 0"),
        "expected default 0 fallback, got: {loop_msg}"
    );
}
