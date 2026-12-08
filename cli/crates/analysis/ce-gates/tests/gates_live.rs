use std::path::Path;

use ce_gates::{GateCheckStatus, GateExecutionEngine};
use ce_storage::GraphStore;

fn resolve_monorepo_root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.."))
}

#[test]
fn execute_real_workspace_gates_against_live_graph_db() {
    let ws_buf = resolve_monorepo_root();
    let ws = ws_buf.as_path();
    let db_path = ws.join(".codeexplorer").join("graph.db");
    if !db_path.is_file() || !ws.join(".codeexplorer").join("gates").is_dir() {
        eprintln!("Skipping live gates test: real workspace or graph.db not present.");
        return;
    }

    let store = GraphStore::open_read_only(&db_path).expect("open real graph.db read-only");
    let report =
        GateExecutionEngine::check_all(&store, ws).expect("execute all real workspace gates");

    eprintln!(
        "Live SIG run: total={} passed={} warn={} failed={} new_violations={} tolerated={} duration={}ms",
        report.total_gates,
        report.passed_count,
        report.warning_count,
        report.failed_count,
        report.new_violations_count,
        report.tolerated_violations_count,
        report.total_duration_ms
    );

    let mut error_gates = Vec::new();
    for res in &report.results {
        if res.status == GateCheckStatus::Error {
            error_gates.push(format!(
                "{}: {}",
                res.gate.id,
                res.error_message.as_deref().unwrap_or("unknown")
            ));
        } else if res.status == GateCheckStatus::FailedNew {
            eprintln!(
                "  [FAIL] {} ({}): {} new / {} total (baseline {})",
                res.gate.id,
                res.gate.name,
                res.new_violations.len(),
                res.violations.len(),
                res.baseline_count
            );
            if let Some(v) = res.new_violations.first() {
                eprintln!(
                    "    sample: file={:?} line={} col={} sym={:?} tgt={:?} msg={:?}",
                    v.file, v.line, v.column, v.symbol, v.target, v.message
                );
            }
        }
    }

    if !error_gates.is_empty() {
        eprintln!("Gates with query execution errors ({}):", error_gates.len());
        for msg in &error_gates {
            eprintln!("  [ERR] {msg}");
        }
    }

    assert!(
        report.total_gates >= 11,
        "Expected >= 11 gates executed, got {}",
        report.total_gates
    );
    assert_eq!(
        report.failed_count, 0,
        "Expected 0 failed gates against monorepo graph.db, got {}",
        report.failed_count
    );
}
