//! Wave 5 regression tests for `ce-gates`:
//! - Path traversal confinement in `FileGateRepository::save_gate`
//! - Starter gate v2/v1 dual interpolation (`SIG-M-B-001` `{route}` and `SIG-A-C-001` `{es_target}`)

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ce_gates::{
    FileGateRepository, GateCategory, GateCheckStatus, GateExecutionEngine, GateRatchetSettings,
    GateSeverity, InvariantDimension, InvariantScope, SemanticGate, starter_gate_catalog,
};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ce_w5_gates_{tag}_{}_{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join(".ce")).expect("create temp workspace");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn sample_gate(id: &str, source: &str) -> SemanticGate {
    SemanticGate {
        id: id.to_owned(),
        name: "Wave 5 Test Gate".to_owned(),
        category: GateCategory::Architectural,
        platform: "agnostic".to_owned(),
        scope: InvariantScope::Method,
        dimension: InvariantDimension::Boundaries,
        severity: GateSeverity::Warning,
        description: None,
        remediation: None,
        message: Some("violation".to_owned()),
        target: None,
        thresholds: None,
        query: "MATCH (n:Function) WHERE false RETURN n".to_owned(),
        ratchet: GateRatchetSettings::default(),
        parameters: Default::default(),
        source: source.to_owned(),
    }
}

#[test]
fn save_gate_blocks_path_traversal_absolute_escapes_and_non_yaml_extensions() {
    let ws = TempDir::new("traversal");
    let repo = FileGateRepository::new(&ws.path);
    let gate = sample_gate("SIG-W5-SEC-001", "Workspace");

    // 1. Relative parent-dir escape via target_path
    let err1 = repo
        .save_gate(&gate, Some(Path::new(".ce/gates/../../escaped.yaml")))
        .expect_err("must reject parent traversal in target_path");
    assert!(
        err1.to_string().contains("outside workspace gates directory"),
        "unexpected error: {err1}"
    );
    assert!(!ws.path.join("escaped.yaml").exists());

    // 2. Absolute path outside workspace
    let outside = std::env::temp_dir().join("ce_w5_outside_evil.yaml");
    let err2 = repo
        .save_gate(&gate, Some(&outside))
        .expect_err("must reject absolute path outside gates dir");
    assert!(
        err2.to_string().contains("outside workspace gates directory"),
        "unexpected error: {err2}"
    );
    assert!(!outside.exists());

    // 3. Non-YAML extension inside .ce/gates/
    let err3 = repo
        .save_gate(&gate, Some(Path::new(".ce/gates/evil.sh")))
        .expect_err("must reject non-yaml extension");
    assert!(
        err3.to_string().contains("outside workspace gates directory"),
        "unexpected error: {err3}"
    );

    // 4. Traversal via `gate.source` when `target_path` is None
    let bad_source_gate = sample_gate("SIG-W5-SEC-002", "../../hijacked.yaml");
    let err4 = repo
        .save_gate(&bad_source_gate, None)
        .expect_err("must reject traversal via gate.source");
    assert!(
        err4.to_string().contains("outside workspace gates directory"),
        "unexpected error: {err4}"
    );
    assert!(!ws.path.parent().expect("parent").join("hijacked.yaml").exists());

    // 5. Legitimate path inside `.ce/gates/` succeeds
    let rel = repo
        .save_gate(&gate, Some(Path::new(".ce/gates/custom/safe-gate.yaml")))
        .expect("valid path inside .ce/gates/ must succeed");
    assert!(rel.ends_with(".ce/gates/custom/safe-gate.yaml"), "rel={rel}");
    assert!(ws.path.join(".ce/gates/custom/safe-gate.yaml").is_file());
}

#[test]
fn starter_gates_interpolate_v2_route_and_external_service_target_cleanly() {
    let ws = TempDir::new("starter_v2_props");
    let db_path = ws.path.join(".ce").join("graph.db");
    let store = GraphStore::open(&db_path).expect("open db");

    let ep_k = NodeKind::Endpoint.id();
    let es_k = NodeKind::ExternalService.id();
    let fn_k = NodeKind::Function.id();
    let proj_k = NodeKind::Project.id();
    let called_by = RelationshipKind::CalledBy.id();

    let sql = format!(
        "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
          (1, 'ep:bare', {ep_k}, 'DELETE:/:id', 'src/routes.ts', 'src/routes.ts', jsonb('{{\"http_method\":\"DELETE\",\"route\":\"/:id\"}}')),
          (2, 'proj:orders', {proj_k}, 'orders-api', 'orders-api', 'orders-api', jsonb('{{}}')),
          (3, 'fn:caller', {fn_k}, 'CallOrders', 'web/client.ts', 'web/client.ts', jsonb('{{}}')),
          (4, 'es:dead', {es_k}, 'orders-api', 'web/client.ts', 'web/client.ts', jsonb('{{\"is_internal\":true,\"target\":\"/api/v2/missing-orders\"}}'));
         INSERT INTO edges (from_id, to_id, kind, properties) VALUES
          (4, 3, {called_by}, jsonb('{{}}'));"
    );
    store.seed_test_sql(&sql).expect("seed v2 properties");

    let catalog = starter_gate_catalog();
    let engine = GateExecutionEngine::new(&store, &ws.path);

    let g_unmounted = catalog
        .iter()
        .find(|g| g.id == "SIG-M-B-001")
        .expect("SIG-M-B-001");
    let r1 = engine.check_gate(g_unmounted);
    assert_eq!(r1.status, GateCheckStatus::FailedNew);
    assert_eq!(r1.violations.len(), 1);
    let msg1 = r1.violations[0].message.as_deref().unwrap_or("");
    assert!(
        msg1.contains("DELETE /:id") && !msg1.contains("{e.route"),
        "expected interpolated v2 route, got: {msg1}"
    );

    let g_dead_egress = catalog
        .iter()
        .find(|g| g.id == "SIG-A-C-001")
        .expect("SIG-A-C-001");
    let r2 = engine.check_gate(g_dead_egress);
    assert_eq!(r2.status, GateCheckStatus::FailedNew);
    assert_eq!(r2.violations.len(), 1);
    assert_eq!(
        r2.violations[0].target.as_deref(),
        Some("/api/v2/missing-orders"),
        "must interpolate es.target instead of caller file_path"
    );
    let msg2 = r2.violations[0].message.as_deref().unwrap_or("");
    assert!(
        msg2.contains("/api/v2/missing-orders") && !msg2.contains("web/client.ts"),
        "got: {msg2}"
    );
}
