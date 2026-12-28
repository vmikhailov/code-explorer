use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ce_gates::{
    FileGateRepository, GateBaseline, GateBaselineEntry, GateCategory, GateCheckStatus,
    GateExecutionEngine, GateFilter, GateFingerprintGenerator, GateRatchetSettings, GateSerializer,
    GateSeverity, GateThresholdSettings, GateViolation, InvariantDimension, InvariantScope,
    RatchetService, SemanticGate, init_starter_gates, parse_violations, starter_gate_catalog,
};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::{GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
use serde_json::{Value, json};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(prefix: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), seq));
        fs::create_dir_all(&root).expect("create temp workspace");
        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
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

struct GraphSeedBuilder {
    nodes: Vec<OwnedNode>,
    edges: Vec<IndexedEdgeRecord>,
}

impl GraphSeedBuilder {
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

    fn add_edge(&mut self, from_nid: i64, to_nid: i64, kind: RelationshipKind, props: Option<Value>) {
        self.edges.push(IndexedEdgeRecord {
            from_nid,
            to_nid,
            kind,
            properties_json: props.map(|v| v.to_string()),
        });
    }

    fn build_store(&self, ws: &Path, db_name: &str) -> GraphStore {
        let db_path = ws.join(db_name);
        let records: Vec<IndexedNodeRecord<'_>> = self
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
        IndexedGraphWriter::write_atomic(&db_path, ws, &records, &self.edges, &[], &[], false)
            .expect("write seeded graph.db");
        GraphStore::open_read_only(&db_path).expect("open seeded GraphStore")
    }
}

fn find_starter_gate(id: &str) -> SemanticGate {
    starter_gate_catalog()
        .into_iter()
        .find(|g| g.id.eq_ignore_ascii_case(id))
        .unwrap_or_else(|| panic!("starter gate '{id}' must exist in catalog"))
}

fn make_gate(id: &str, name: &str, query: &str) -> SemanticGate {
    SemanticGate {
        id: id.to_owned(),
        category: GateCategory::Architectural,
        platform: "agnostic".to_owned(),
        scope: InvariantScope::Module,
        dimension: InvariantDimension::Boundaries,
        name: name.to_owned(),
        severity: GateSeverity::Error,
        description: None,
        remediation: None,
        message: None,
        target: None,
        thresholds: None,
        query: query.to_owned(),
        ratchet: GateRatchetSettings::default(),
        parameters: BTreeMap::new(),
        source: "Test".to_owned(),
    }
}

fn make_violation(gate_id: &str, file: &str, symbol: &str, target: &str, fp: &str) -> GateViolation {
    GateViolation {
        gate_id: gate_id.to_owned(),
        file: Some(file.to_owned()),
        line: 10,
        column: 1,
        symbol: Some(symbol.to_owned()),
        target: Some(target.to_owned()),
        message: None,
        node_id: None,
        target_node_id: None,
        fingerprint: fp.to_owned(),
    }
}

// 1. FingerprintGenerator_IsLineShiftImmune
#[test]
fn fingerprint_generator_is_line_shift_immune() {
    let fp1 = GateFingerprintGenerator::generate(
        "SIG-001",
        Some("src/Core/Parser.cs"),
        Some("MyParser"),
        Some("TargetType"),
        1,
    );
    let fp2 = GateFingerprintGenerator::generate(
        "SIG-001",
        Some("src/Core/Parser.cs"),
        Some("MyParser"),
        Some("TargetType"),
        1,
    );

    assert_eq!(fp2, fp1);
    assert!(!fp1.is_empty());

    // Path normalization
    let fp3 = GateFingerprintGenerator::generate(
        "SIG-001",
        Some(r".\src\Core\Parser.cs"),
        Some("MyParser"),
        Some("TargetType"),
        1,
    );
    assert_eq!(fp3, fp1);

    // Distinct symbols produce distinct fingerprints
    let fp_other = GateFingerprintGenerator::generate(
        "SIG-001",
        Some("src/Core/Parser.cs"),
        Some("OtherParser"),
        Some("TargetType"),
        1,
    );
    assert_ne!(fp_other, fp1);

    // Occurrence #1 is identical to default (0/1), while #2 and #3 are distinct
    let fp_occ0 = GateFingerprintGenerator::generate(
        "SIG-001",
        Some("src/Core/Parser.cs"),
        Some("MyParser"),
        Some("TargetType"),
        0,
    );
    let fp_occ1 = GateFingerprintGenerator::generate(
        "SIG-001",
        Some("src/Core/Parser.cs"),
        Some("MyParser"),
        Some("TargetType"),
        1,
    );
    let fp_occ2 = GateFingerprintGenerator::generate(
        "SIG-001",
        Some("src/Core/Parser.cs"),
        Some("MyParser"),
        Some("TargetType"),
        2,
    );
    let fp_occ3 = GateFingerprintGenerator::generate(
        "SIG-001",
        Some("src/Core/Parser.cs"),
        Some("MyParser"),
        Some("TargetType"),
        3,
    );
    assert_eq!(fp_occ0, fp1);
    assert_eq!(fp_occ1, fp1);
    assert_ne!(fp_occ2, fp1);
    assert_ne!(fp_occ3, fp1);
    assert_ne!(fp_occ3, fp_occ2);
}

// 2. GateSerializer_ParsesYamlManifestCorrectly
#[test]
fn gate_serializer_parses_yaml_manifest_correctly() {
    let yaml = r#"
id: SIG-TEST-001
scope: Module
dimension: Boundaries
name: Test Layer Invariant
severity: Error
description: "Test description"
remediation: "Fix the boundary"
query: |
  MATCH (a:Type)-[:CALLS]->(b:Type)
  RETURN a.file AS file, a.line AS line, a.name AS symbol, b.name AS target, 'forbidden call' AS message
ratchet:
  enabled: true
  baseline: baselines/SIG-TEST-001.json
"#;

    let gate = GateSerializer::deserialize_gate(yaml, "custom.yaml").expect("deserialize gate");

    assert_eq!(gate.id, "SIG-TEST-001");
    assert_eq!(gate.scope, InvariantScope::Module);
    assert_eq!(gate.category, GateCategory::Architectural);
    assert_eq!(gate.platform, "agnostic");
    assert_eq!(gate.dimension, InvariantDimension::Boundaries);
    assert_eq!(gate.name, "Test Layer Invariant");
    assert_eq!(gate.severity, GateSeverity::Error);
    assert_eq!(gate.coordinate_code(), "[M, B]");
    assert!(gate.ratchet.enabled);
    assert_eq!(
        gate.ratchet.baseline.as_deref(),
        Some("baselines/SIG-TEST-001.json")
    );
    assert!(gate.query.contains("MATCH (a:Type)"));
}

// 3. GateSerializer_RoundTripsCategoryAndPlatform
#[test]
fn gate_serializer_round_trips_category_and_platform() {
    let mut original = make_gate("SIG-PLAT-001", "Platform Gate", "MATCH (n) RETURN n");
    original.category = GateCategory::Platform;
    original.platform = "dotnet".to_owned();
    original.scope = InvariantScope::Service;
    original.dimension = InvariantDimension::Boundaries;
    original.severity = GateSeverity::Warning;

    let yaml = GateSerializer::serialize_gate(&original).expect("serialize gate");
    assert!(yaml.contains("category: Platform"));
    assert!(yaml.contains("platform: dotnet"));

    let restored = GateSerializer::deserialize_gate(&yaml, "roundtrip.yaml").expect("reparse");
    assert_eq!(restored.category, GateCategory::Platform);
    assert_eq!(restored.platform, "dotnet");
}

// 4. GateSerializer_RoundTripsBaselineJson
#[test]
fn gate_serializer_round_trips_baseline_json() {
    let baseline = GateBaseline {
        gate_id: "SIG-TEST-001".to_owned(),
        allowed_violations: 2,
        entries: vec![
            GateBaselineEntry {
                fingerprint: "hash1".to_owned(),
                file: Some("src/A.cs".to_owned()),
                line: 0,
                column: 0,
                symbol: Some("ClassA".to_owned()),
                target: Some("ClassB".to_owned()),
                acknowledged_at: None,
                reason: Some("Legacy debt".to_owned()),
            },
            GateBaselineEntry {
                fingerprint: "hash2".to_owned(),
                file: Some("src/C.cs".to_owned()),
                line: 0,
                column: 0,
                symbol: Some("ClassC".to_owned()),
                target: Some("ClassD".to_owned()),
                acknowledged_at: None,
                reason: None,
            },
        ],
    };

    let json = GateSerializer::serialize_baseline(&baseline).expect("serialize baseline");
    let restored = GateSerializer::deserialize_baseline(&json).expect("deserialize baseline");

    assert_eq!(restored.gate_id, baseline.gate_id);
    assert_eq!(restored.allowed_violations, 2);
    assert_eq!(restored.entries.len(), 2);
    assert_eq!(restored.entries[0].fingerprint, "hash1");
}

// 5. RatchetService_EvaluatesViolationsAgainstBaseline
#[test]
fn ratchet_service_evaluates_violations_against_baseline() {
    let gate = make_gate("SIG-001", "Test", "MATCH (n) RETURN n");

    // 1. Zero violations = Passed
    let ev1 = RatchetService::evaluate(&gate, &[], None);
    assert_eq!(ev1.status, GateCheckStatus::Passed);
    assert!(ev1.new_violations.is_empty());

    // 2. Violations without baseline = FailedNew
    let v1 = make_violation("SIG-001", "A.cs", "Foo", "Bar", "fp1");
    let ev2 = RatchetService::evaluate(&gate, std::slice::from_ref(&v1), None);
    assert_eq!(ev2.status, GateCheckStatus::FailedNew);
    assert_eq!(ev2.new_violations.len(), 1);

    // 3. Violations recognized in baseline = PassedTolerated
    let baseline = GateBaseline {
        gate_id: "SIG-001".to_owned(),
        allowed_violations: 1,
        entries: vec![GateBaselineEntry {
            fingerprint: "fp1".to_owned(),
            file: None,
            line: 0,
            column: 0,
            symbol: None,
            target: None,
            acknowledged_at: None,
            reason: None,
        }],
    };
    let ev3 = RatchetService::evaluate(&gate, std::slice::from_ref(&v1), Some(&baseline));
    assert_eq!(ev3.status, GateCheckStatus::PassedTolerated);
    assert!(ev3.new_violations.is_empty());
    assert_eq!(ev3.tolerated_violations.len(), 1);
    assert_eq!(ev3.baseline_count, 1);

    // 4. Additional un-baselined violation = FailedNew
    let v2 = make_violation("SIG-001", "B.cs", "Baz", "Qux", "fp2");
    let ev4 = RatchetService::evaluate(&gate, &[v1, v2], Some(&baseline));
    assert_eq!(ev4.status, GateCheckStatus::FailedNew);
    assert_eq!(ev4.new_violations.len(), 1);
    assert_eq!(ev4.new_violations[0].fingerprint, "fp2");
    assert_eq!(ev4.tolerated_violations.len(), 1);
}

// 6. RatchetService_RatchetsDownAllowedDebt
#[test]
fn ratchet_service_ratchets_down_allowed_debt() {
    let gate = make_gate("SIG-001", "Test", "MATCH (n) RETURN n");
    let initial_baseline = GateBaseline {
        gate_id: "SIG-001".to_owned(),
        allowed_violations: 5,
        entries: ["fp1", "fp2", "fp3"]
            .into_iter()
            .map(|fp| GateBaselineEntry {
                fingerprint: fp.to_owned(),
                file: None,
                line: 0,
                column: 0,
                symbol: None,
                target: None,
                acknowledged_at: None,
                reason: None,
            })
            .collect(),
    };

    // 2 violations fixed, only fp1 remains
    let current = vec![make_violation("SIG-001", "A.cs", "A", "B", "fp1")];
    let updated = RatchetService::create_updated_baseline(&gate, &current, Some(&initial_baseline));
    assert_eq!(updated.allowed_violations, 1);
    assert_eq!(updated.entries.len(), 1);
    assert_eq!(updated.entries[0].fingerprint, "fp1");
}

// 7. FileGateRepository_LoadsBuiltInAndWorkspaceGates
#[test]
fn file_gate_repository_loads_builtin_and_workspace_gates() {
    let ws = TempWorkspace::new("ce_gate_repo_load");
    let repo = FileGateRepository::new(ws.path());

    // Clean workspace has no workspace gates by default
    let initial = repo.get_all_gates().expect("get_all_gates");
    assert!(initial.is_empty());

    // Init starter gates directory and catalog
    let (written, _) = init_starter_gates(ws.path(), None, false).expect("init_starter_gates");
    assert!(!written.is_empty());

    // Add custom workspace gate
    let custom_gate_path = repo.gates_dir().join("SIG-CUSTOM-001.yaml");
    let custom_yaml = r#"
id: SIG-CUSTOM-001
scope: System
dimension: Rules
name: Custom Gate
query: "MATCH (n) RETURN n"
"#;
    fs::write(&custom_gate_path, custom_yaml).expect("write custom gate");

    let refreshed = repo.get_all_gates().expect("refresh gates");
    assert!(refreshed.iter().any(|g| g.id == "SIG-CUSTOM-001"));

    let fetched = repo
        .get_gate_by_id("SIG-CUSTOM-001")
        .expect("get_gate_by_id")
        .expect("custom gate found");
    assert_eq!(fetched.name, "Custom Gate");
}

// 8. FileGateRepository_InitStarterGates_CreatesDirectoriesAndTemplate
#[test]
fn file_gate_repository_init_starter_gates_creates_directories_and_templates() {
    let ws = TempWorkspace::new("ce_gate_repo_init");
    let (written, skipped) = init_starter_gates(ws.path(), None, false).expect("init_starter_gates");
    assert!(!written.is_empty());
    assert_eq!(skipped, 0);

    let repo = FileGateRepository::new(ws.path());
    assert!(repo.gates_dir().is_dir());
    assert!(repo.baselines_dir().is_dir());
    assert!(
        repo.gates_dir()
            .join("architectural")
            .join("sig-m-r-001.yaml")
            .is_file()
    );
}

// 9. GateExecutionEngine_FiltersByCategoryAndPlatform
#[test]
fn gate_execution_engine_filters_by_category_and_platform() {
    let ws = TempWorkspace::new("ce_gate_filter");
    let store = GraphSeedBuilder::new().build_store(ws.path(), "filter.db");
    let engine = GateExecutionEngine::new(&store, ws.path());

    let mut g1 = make_gate("G1", "A1", "MATCH (n) RETURN n");
    g1.category = GateCategory::Architectural;
    g1.platform = "agnostic".to_owned();

    let mut g2 = make_gate("G2", "A2", "MATCH (n) RETURN n");
    g2.category = GateCategory::Architectural;
    g2.platform = "agnostic".to_owned();

    let mut g3 = make_gate("G3", "P1", "MATCH (n) RETURN n");
    g3.category = GateCategory::Platform;
    g3.platform = "dotnet".to_owned();

    let mut g4 = make_gate("G4", "P2", "MATCH (n) RETURN n");
    g4.category = GateCategory::Platform;
    g4.platform = "typescript".to_owned();

    let gates = vec![g1, g2, g3, g4];

    let arch_suite = engine
        .check_suite(
            Some(&gates),
            Some(&GateFilter {
                category: Some(GateCategory::Architectural),
                ..Default::default()
            }),
        )
        .expect("arch suite");
    let arch_ids: Vec<&str> = arch_suite.results.iter().map(|r| r.gate.id.as_str()).collect();
    assert_eq!(arch_ids, vec!["G1", "G2"]);

    let plat_suite = engine
        .check_suite(
            Some(&gates),
            Some(&GateFilter {
                category: Some(GateCategory::Platform),
                ..Default::default()
            }),
        )
        .expect("platform suite");
    let plat_ids: Vec<&str> = plat_suite.results.iter().map(|r| r.gate.id.as_str()).collect();
    assert_eq!(plat_ids, vec!["G3", "G4"]);

    let dotnet_suite = engine
        .check_suite(
            Some(&gates),
            Some(&GateFilter {
                platform: Some("dotnet".to_owned()),
                ..Default::default()
            }),
        )
        .expect("dotnet suite");
    let dotnet_ids: Vec<&str> = dotnet_suite.results.iter().map(|r| r.gate.id.as_str()).collect();
    assert_eq!(dotnet_ids, vec!["G3"]);

    let ts_suite = engine
        .check_suite(
            Some(&gates),
            Some(&GateFilter {
                platform: Some("typescript".to_owned()),
                ..Default::default()
            }),
        )
        .expect("ts suite");
    let ts_ids: Vec<&str> = ts_suite.results.iter().map(|r| r.gate.id.as_str()).collect();
    assert_eq!(ts_ids, vec!["G4"]);
}

// 10. GateExecutionEngine_EvaluatesGateWithZeroMatchContract
#[test]
fn gate_execution_engine_evaluates_gate_with_zero_match_contract() {
    let ws = TempWorkspace::new("ce_gate_zero_match");
    let gate = make_gate(
        "SIG-MOCK-001",
        "Mock Gate",
        "MATCH (a:Function)-[:CALLS]->(b:Function) RETURN a.file_path AS file, a.start_line AS line, a.name AS symbol, b.name AS target, 'Illegal call' AS message",
    );

    // 1. Zero rows returned -> Passed
    let empty_store = GraphSeedBuilder::new().build_store(ws.path(), "empty.db");
    let repo = FileGateRepository::new(ws.path());
    let engine_empty = GateExecutionEngine::with_repository(&empty_store, repo.clone());
    let res1 = engine_empty.check_gate(&gate);
    assert_eq!(res1.status, GateCheckStatus::Passed);
    assert!(res1.violations.is_empty());

    // 2. Rows returned without baseline -> FailedNew
    let mut b = GraphSeedBuilder::new();
    let a = b.add_node(
        "fn:my_parser",
        NodeKind::Function,
        "MyParser",
        Some("src/Core/Parser.cs"),
        Some("src/Core/Parser.cs"),
        json!({ "name": "MyParser", "file_path": "src/Core/Parser.cs", "start_line": 42 }),
    );
    let tgt = b.add_node(
        "fn:bad_target",
        NodeKind::Function,
        "BadTarget",
        Some("src/Bad.cs"),
        Some("src/Bad.cs"),
        json!({ "name": "BadTarget", "file_path": "src/Bad.cs", "start_line": 10 }),
    );
    b.add_edge(a, tgt, RelationshipKind::Calls, None);
    let populated_store = b.build_store(ws.path(), "populated.db");

    let engine = GateExecutionEngine::with_repository(&populated_store, repo.clone());
    let res2 = engine.check_gate(&gate);
    assert_eq!(res2.status, GateCheckStatus::FailedNew);
    assert_eq!(res2.violations.len(), 1);
    assert_eq!(res2.violations[0].file.as_deref(), Some("src/Core/Parser.cs"));
    assert_eq!(res2.violations[0].line, 42);
    assert_eq!(res2.violations[0].symbol.as_deref(), Some("MyParser"));

    // 3. Save baseline -> PassedTolerated
    let baseline = RatchetService::create_updated_baseline(&gate, &res2.violations, None);
    repo.save_baseline(&baseline, &gate).expect("save baseline");

    let res3 = engine.check_gate(&gate);
    assert_eq!(res3.status, GateCheckStatus::PassedTolerated);
    assert!(res3.new_violations.is_empty());
    assert_eq!(res3.tolerated_violations.len(), 1);
}

// 11. Gate_SIG_M_I_001_DetectsHardcodedCallArgumentsAndToleratesAllowedPatterns
#[test]
fn gate_sig_m_i_001_detects_hardcoded_call_arguments_and_tolerates_allowed_patterns() {
    let ws = TempWorkspace::new("ce_gate_mi001");
    let mut b = GraphSeedBuilder::new();

    let fn_process = b.add_node(
        "ws:sym:Services/AuthService.cs:Function:Process",
        NodeKind::Function,
        "Process",
        Some("Services/AuthService.cs"),
        Some("Services/AuthService.cs"),
        json!({
            "name": "Process",
            "file_path": "Services/AuthService.cs",
            "start_line": 10,
            "is_test": false
        }),
    );

    let lits = [
        ("lit:1", "AssignRole", "SuperAdmin", 13, "Business"),
        ("lit:2", "InvokeTarget", "https://api.internal/v1", 14, "Business"),
        ("lit:3", "new ParamHolder", "secret-key", 15, "Business"),
        ("lit:4", "Console.WriteLine", "Logging text", 20, "Logging"),
        ("lit:5", "LogInformation", "Processing user", 21, "Logging"),
        ("lit:6", "string.Format", "Template {0}", 22, "Formatting"),
    ];
    for (id, callee, value, line, role) in lits {
        let lid = b.add_node(
            id,
            NodeKind::CallLiteral,
            value,
            Some("Services/AuthService.cs"),
            Some("Services/AuthService.cs"),
            json!({
                "callee": callee,
                "value": value,
                "line": line,
                "role": role,
                "is_test": false
            }),
        );
        b.add_edge(fn_process, lid, RelationshipKind::PassesLiteral, None);
    }

    let store = b.build_store(ws.path(), "sig_mi001.db");
    let repo = FileGateRepository::new(ws.path());
    let engine = GateExecutionEngine::with_repository(&store, repo.clone());
    let mut gate = make_gate(
        "SIG-M-I-001",
        "Disallow Hardcoded Call Arguments",
        "MATCH (caller:Function)-[:PASSES_LITERAL]->(lit:CallLiteral) WHERE NOT caller.is_test AND NOT lit.is_test AND lit.role = 'Business' RETURN caller, lit",
    );
    gate.target = Some("{lit.callee}".to_owned());
    gate.message = Some("Hardcoded string literal \"{lit.value}\" passed to {lit.callee}".to_owned());
    gate.ratchet = GateRatchetSettings {
        enabled: true,
        baseline: Some("baselines/SIG-M-I-001.json".to_owned()),
    };

    // 1. Check without baseline -> fails with exactly 3 new violations
    let res1 = engine.check_gate(&gate);
    assert_eq!(res1.status, GateCheckStatus::FailedNew);
    assert_eq!(res1.violations.len(), 3);

    let targets: Vec<&str> = res1
        .violations
        .iter()
        .filter_map(|v| v.target.as_deref())
        .collect();
    assert!(targets.contains(&"AssignRole"));
    assert!(targets.contains(&"InvokeTarget"));
    assert!(targets.contains(&"new ParamHolder"));
    assert!(
        res1.violations
            .iter()
            .any(|v| v.message.as_deref().is_some_and(|m| m.contains("SuperAdmin")))
    );

    // 2. Save baseline -> passes as tolerated
    let baseline = RatchetService::create_updated_baseline(&gate, &res1.violations, None);
    repo.save_baseline(&baseline, &gate).expect("save baseline");

    let res2 = engine.check_gate(&gate);
    assert_eq!(res2.status, GateCheckStatus::PassedTolerated);
    assert!(res2.new_violations.is_empty());
    assert_eq!(res2.tolerated_violations.len(), 3);
}

// 12. Gate_SIG_M_I_002_DetectsMethodsExceeding500Lines
#[test]
fn gate_sig_m_i_002_detects_methods_exceeding_500_lines() {
    let ws = TempWorkspace::new("ce_gate_mi002");
    let mut b = GraphSeedBuilder::new();
    b.add_node(
        "ws:sym:Services/LongService.cs:Function:MonsterMethod",
        NodeKind::Function,
        "MonsterMethod",
        Some("Services/LongService.cs"),
        Some("Services/LongService.cs"),
        json!({
            "name": "MonsterMethod",
            "file_path": "Services/LongService.cs",
            "start_line": 3,
            "end_line": 516,
            "loc": 514,
            "is_test": false
        }),
    );
    b.add_node(
        "ws:sym:Services/LongService.cs:Function:ShortMethod",
        NodeKind::Function,
        "ShortMethod",
        Some("Services/LongService.cs"),
        Some("Services/LongService.cs"),
        json!({
            "name": "ShortMethod",
            "file_path": "Services/LongService.cs",
            "start_line": 517,
            "end_line": 519,
            "loc": 3,
            "is_test": false
        }),
    );

    let store = b.build_store(ws.path(), "sig_mi002.db");
    let repo = FileGateRepository::new(ws.path());
    let engine = GateExecutionEngine::with_repository(&store, repo.clone());
    let gate = find_starter_gate("SIG-M-R-001");

    let res1 = engine.check_gate(&gate);
    assert_eq!(res1.status, GateCheckStatus::FailedNew);
    assert_eq!(res1.violations.len(), 1);
    assert_eq!(res1.violations[0].symbol.as_deref(), Some("MonsterMethod"));
    assert!(
        res1.violations[0]
            .target
            .as_deref()
            .is_some_and(|t| t.contains("lines"))
    );
    assert!(
        res1.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("MonsterMethod"))
    );

    let baseline = RatchetService::create_updated_baseline(&gate, &res1.violations, None);
    repo.save_baseline(&baseline, &gate).expect("save baseline");

    let res2 = engine.check_gate(&gate);
    assert_eq!(res2.status, GateCheckStatus::PassedTolerated);
    assert!(res2.new_violations.is_empty());
    assert_eq!(res2.tolerated_violations.len(), 1);
}

// 13. Gate_SIG_M_R_001_DetectsMethodsExceeding500Lines
#[test]
fn gate_sig_m_r_001_detects_methods_exceeding_500_lines() {
    let ws = TempWorkspace::new("ce_gate_mr001");
    let mut b = GraphSeedBuilder::new();
    b.add_node(
        "ws:sym:ServicesR/LongServiceR.cs:Function:MonsterMethod",
        NodeKind::Function,
        "MonsterMethod",
        Some("ServicesR/LongServiceR.cs"),
        Some("ServicesR/LongServiceR.cs"),
        json!({
            "name": "MonsterMethod",
            "file_path": "ServicesR/LongServiceR.cs",
            "start_line": 3,
            "end_line": 516,
            "loc": 514,
            "is_test": false
        }),
    );
    b.add_node(
        "ws:sym:ServicesR/LongServiceR.cs:Function:ShortMethod",
        NodeKind::Function,
        "ShortMethod",
        Some("ServicesR/LongServiceR.cs"),
        Some("ServicesR/LongServiceR.cs"),
        json!({
            "name": "ShortMethod",
            "file_path": "ServicesR/LongServiceR.cs",
            "start_line": 517,
            "end_line": 519,
            "loc": 3,
            "is_test": false
        }),
    );

    let store = b.build_store(ws.path(), "sig_mr001.db");
    let repo = FileGateRepository::new(ws.path());
    let engine = GateExecutionEngine::with_repository(&store, repo.clone());
    let gate = find_starter_gate("SIG-M-R-001");

    let res1 = engine.check_gate(&gate);
    assert_eq!(res1.status, GateCheckStatus::FailedNew);
    assert_eq!(res1.violations.len(), 1);
    assert_eq!(res1.violations[0].symbol.as_deref(), Some("MonsterMethod"));
    assert!(
        res1.violations[0]
            .target
            .as_deref()
            .is_some_and(|t| t.contains("lines"))
    );
    assert!(
        res1.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("MonsterMethod"))
    );

    let baseline = RatchetService::create_updated_baseline(&gate, &res1.violations, None);
    repo.save_baseline(&baseline, &gate).expect("save baseline");

    let res2 = engine.check_gate(&gate);
    assert_eq!(res2.status, GateCheckStatus::PassedTolerated);
    assert!(res2.new_violations.is_empty());
    assert_eq!(res2.tolerated_violations.len(), 1);
}

// 14. Test_Gate_SigMI001_OnlyFlagsBusinessLiterals_ExcludesClassifiedRoles
#[test]
fn test_gate_sig_mi001_only_flags_business_literals_excludes_classified_roles() {
    let ws = TempWorkspace::new("ce_gate_mi001_roles");
    let mut b = GraphSeedBuilder::new();
    let fn_get_order = b.add_node(
        "ws:sym:OrderApi/OrderController.cs:Function:GetOrder",
        NodeKind::Function,
        "GetOrder",
        Some("OrderApi/OrderController.cs"),
        Some("OrderApi/OrderController.cs"),
        json!({
            "name": "GetOrder",
            "file_path": "OrderApi/OrderController.cs",
            "start_line": 22,
            "is_test": false
        }),
    );

    let lits = [
        ("lit:log", "_logger.LogInformation", "Getting order with filter: {Filter}", 24, "Logging"),
        ("lit:cfg", "_config.GetConnectionString", "DefaultConnection", 25, "Configuration"),
        ("lit:biz", "_orderService.Process", "HARDCODED_PAYMENT_STATUS", 26, "Business"),
    ];
    for (id, callee, value, line, role) in lits {
        let lid = b.add_node(
            id,
            NodeKind::CallLiteral,
            value,
            Some("OrderApi/OrderController.cs"),
            Some("OrderApi/OrderController.cs"),
            json!({
                "callee": callee,
                "value": value,
                "line": line,
                "role": role,
                "is_test": false
            }),
        );
        b.add_edge(fn_get_order, lid, RelationshipKind::PassesLiteral, None);
    }

    let store = b.build_store(ws.path(), "sig_mi001_roles.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let mut gate = make_gate(
        "SIG-M-I-001",
        "Disallow Hardcoded Call Arguments",
        "MATCH (caller:Function)-[:PASSES_LITERAL]->(lit:CallLiteral) WHERE NOT caller.is_test AND NOT lit.is_test AND lit.role = 'Business' RETURN caller, lit",
    );
    gate.target = Some("{lit.callee}".to_owned());
    gate.message = Some("Hardcoded string literal \"{lit.value}\" passed to {lit.callee}".to_owned());
    gate.ratchet = GateRatchetSettings {
        enabled: true,
        baseline: Some("baselines/SIG-M-I-001.json".to_owned()),
    };

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert_eq!(res.violations[0].symbol.as_deref(), Some("GetOrder"));
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("HARDCODED_PAYMENT_STATUS"))
    );
}

// 15. Test_Gate_SigMI005_FlagsEmptyCatchWithoutComment_AllowsCommentedOrHandled
#[test]
fn test_gate_sig_mi005_flags_empty_catch_without_comment_allows_commented_or_handled() {
    let ws = TempWorkspace::new("ce_gate_mi005");
    let mut b = GraphSeedBuilder::new();
    b.add_node(
        "ws:scope:Services/WorkerService.cs:catch:12:9",
        NodeKind::Scope,
        "Exception",
        Some("Services/WorkerService.cs"),
        Some("Services/WorkerService.cs"),
        json!({
            "kind": "catch",
            "exception_type": "Exception",
            "file_path": "Services/WorkerService.cs",
            "start_line": 12,
            "is_empty": true
        }),
    );
    b.add_node(
        "ws:scope:Services/WorkerService.cs:catch:23:9",
        NodeKind::Scope,
        "Exception",
        Some("Services/WorkerService.cs"),
        Some("Services/WorkerService.cs"),
        json!({
            "kind": "catch",
            "exception_type": "Exception",
            "file_path": "Services/WorkerService.cs",
            "start_line": 23,
            "is_empty": true,
            "has_comment": true
        }),
    );
    b.add_node(
        "ws:scope:Services/WorkerService.cs:catch:34:9",
        NodeKind::Scope,
        "Exception",
        Some("Services/WorkerService.cs"),
        Some("Services/WorkerService.cs"),
        json!({
            "kind": "catch",
            "exception_type": "Exception",
            "file_path": "Services/WorkerService.cs",
            "start_line": 34
        }),
    );

    let store = b.build_store(ws.path(), "sig_mi005.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let gate = find_starter_gate("SIG-M-I-005");

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert_eq!(res.violations[0].symbol.as_deref(), Some("Exception"));
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("Empty catch block without an explanatory comment"))
    );
}

// 16. Test_Gate_SigAC001_FlagsDeadInternalEgress
#[test]
fn test_gate_sig_ac001_flags_dead_internal_egress() {
    let ws = TempWorkspace::new("ce_gate_ac001");
    let mut b = GraphSeedBuilder::new();

    let fn_node = b.add_node(
        "fn:1",
        NodeKind::Function,
        "FetchOrders",
        Some("src/orderService.ts"),
        Some("src/orderService.ts"),
        json!({
            "name": "FetchOrders",
            "path": "src/orderService.ts",
            "file_path": "src/orderService.ts",
            "start_line": 10
        }),
    );
    b.add_node(
        "ws:p:order-service",
        NodeKind::Project,
        "order-service",
        None,
        None,
        json!({ "name": "order-service" }),
    );
    b.add_node(
        "ws:p:user-service",
        NodeKind::Project,
        "user-service",
        None,
        None,
        json!({ "name": "user-service" }),
    );
    let es_dead = b.add_node(
        "es:dead",
        NodeKind::ExternalService,
        "order-service",
        Some("/api/v1/non-existent-orders"),
        None,
        json!({
            "name": "order-service",
            "path": "/api/v1/non-existent-orders",
            "is_internal": true
        }),
    );
    let es_valid = b.add_node(
        "es:valid",
        NodeKind::ExternalService,
        "user-service",
        Some("/api/v1/users"),
        None,
        json!({
            "name": "user-service",
            "path": "/api/v1/users",
            "is_internal": true
        }),
    );
    // External service targeting an external/unindexed service not in workspace Projects
    let es_outside = b.add_node(
        "es:outside",
        NodeKind::ExternalService,
        "billing-service",
        Some("/api/v1/payments"),
        None,
        json!({
            "name": "billing-service",
            "path": "/api/v1/payments",
            "is_internal": true
        }),
    );
    let ep_node = b.add_node(
        "ep:users",
        NodeKind::Endpoint,
        "GetUsers",
        None,
        None,
        json!({
            "name": "GetUsers",
            "route": "/api/v1/users"
        }),
    );

    b.add_edge(es_dead, fn_node, RelationshipKind::CalledBy, None);
    b.add_edge(es_valid, fn_node, RelationshipKind::CalledBy, None);
    b.add_edge(es_outside, fn_node, RelationshipKind::CalledBy, None);
    b.add_edge(es_valid, ep_node, RelationshipKind::CallsEndpoint, None);

    let store = b.build_store(ws.path(), "sig_ac001.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let gate = find_starter_gate("SIG-A-C-001");

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert_eq!(res.violations[0].symbol.as_deref(), Some("FetchOrders"));
    assert_eq!(
        res.violations[0].target.as_deref(),
        Some("/api/v1/non-existent-orders")
    );
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("Internal HTTP call to non-existent endpoint /api/v1/non-existent-orders"))
    );
}

// 17. GateCheck_EndpointIdentityUniqueness_DetectsDuplicates
#[test]
fn gate_check_endpoint_identity_uniqueness_detects_duplicates() {
    let ws = TempWorkspace::new("ce_gate_ep_dup");
    let mut b = GraphSeedBuilder::new();

    let proj = b.add_node(
        "ws:p:order-service",
        NodeKind::Project,
        "order-service",
        Some("src/services/order-service"),
        None,
        json!({ "name": "order-service", "path": "src/services/order-service" }),
    );
    let ep1 = b.add_node(
        "ws:ep:order-service:GET:/ping",
        NodeKind::Endpoint,
        "GET:/ping",
        Some("src/services/order-service/src/index.ts"),
        None,
        json!({
            "name": "GET:/ping",
            "http_method": "GET",
            "route": "/ping",
            "path": "src/services/order-service/src/index.ts"
        }),
    );
    let ep2 = b.add_node(
        "ws:ep:order-service-legacy:GET:/ping",
        NodeKind::Endpoint,
        "GET:/ping",
        Some("src/services/order-service/src/index.ts"),
        None,
        json!({
            "name": "GET:/ping",
            "http_method": "GET",
            "route": "/ping",
            "path": "src/services/order-service/src/index.ts"
        }),
    );
    b.add_edge(ep1, proj, RelationshipKind::DeclaredIn, None);
    b.add_edge(ep2, proj, RelationshipKind::DeclaredIn, None);

    let store = b.build_store(ws.path(), "graph_ep_dup.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let gate = find_starter_gate("SIG-M-C-001");

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("Duplicate endpoint route declared in project order-service"))
    );
}

// 18. GateCheck_SqlTableSanitization_DetectsInvalidKeywordTable
#[test]
fn gate_check_sql_table_sanitization_detects_invalid_keyword_table() {
    let ws = TempWorkspace::new("ce_gate_tbl_san");
    let mut b = GraphSeedBuilder::new();
    b.add_node("ws:db:orders", NodeKind::Table, "orders", None, None, json!({ "name": "orders" }));
    b.add_node("ws:db:skip", NodeKind::Table, "SKIP", None, None, json!({ "name": "SKIP" }));

    let store = b.build_store(ws.path(), "graph_tbl_san.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let mut gate = make_gate(
        "SIG-S-C-001",
        "SQL Table Entity Sanitization",
        "MATCH (t:Table) WHERE t.name IN ['SKIP', 'LOCKED', 'NOWAIT', 'RETURNING', 'CASCADE', 'RESTRICT', 'CONFLICT', 'DO', 'NOTHING', 'FETCH', 'NEXT', 'ROWS', 'ONLY', 'ROW', 'FIRST', 'LAST', 'FILTER', 'MATERIALIZED', 'COLLATE', 'CHECK', 'CONSTRAINT', 'DEFAULT'] OR t.name CONTAINS ' ' OR t.name CONTAINS '`' OR t.name CONTAINS '(' OR t.name CONTAINS ')' OR t.name CONTAINS ';' RETURN t",
    );
    gate.target = Some("{t.name}".to_owned());
    gate.message = Some("Invalid or keyword SQL Table entity detected in graph: {t.name}".to_owned());

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert_eq!(res.violations[0].symbol.as_deref(), Some("SKIP"));
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("Invalid or keyword SQL Table entity detected in graph: SKIP"))
    );
}

// 19. GateCheck_UnmountedExpressRoute_DetectsBareParamRoute
#[test]
fn gate_check_unmounted_express_route_detects_bare_param_route() {
    let ws = TempWorkspace::new("ce_gate_unmounted_ep");
    let mut b = GraphSeedBuilder::new();
    b.add_node(
        "ws:ep:orders:GET:/api/orders/:id",
        NodeKind::Endpoint,
        "GET:/api/orders/:id",
        Some("src/services/orders/routes.ts"),
        None,
        json!({
            "name": "GET:/api/orders/:id",
            "http_method": "GET",
            "route": "/api/orders/:id",
            "path": "src/services/orders/routes.ts"
        }),
    );
    b.add_node(
        "ws:ep:orders:DELETE:/:id",
        NodeKind::Endpoint,
        "DELETE:/:id",
        Some("src/services/orders/routes.ts"),
        None,
        json!({
            "name": "DELETE:/:id",
            "http_method": "DELETE",
            "route": "/:id",
            "path": "src/services/orders/routes.ts"
        }),
    );

    let store = b.build_store(ws.path(), "graph_unmounted_ep.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let gate = find_starter_gate("SIG-M-B-001");

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert_eq!(res.violations[0].symbol.as_deref(), Some("DELETE:/:id"));
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("Unmounted parameter root route detected: DELETE /:id"))
    );
}

// 20. GateCheck_OntologyLayerStrictHierarchy_DetectsBackwardDependency
#[test]
fn gate_check_ontology_layer_strict_hierarchy_detects_backward_dependency() {
    let ws = TempWorkspace::new("ce_gate_onto_hier");
    let mut b = GraphSeedBuilder::new();
    let l1 = b.add_node(
        "ws:sym:cli/src/Core/CodeExplorer.Core/Common/Nodes/Layer1_Physical/FileNode.cs:Type:FileNode",
        NodeKind::Type,
        "FileNode",
        Some("cli/src/Core/CodeExplorer.Core/Common/Nodes/Layer1_Physical/FileNode.cs"),
        Some("cli/src/Core/CodeExplorer.Core/Common/Nodes/Layer1_Physical/FileNode.cs"),
        json!({
            "name": "FileNode"
        }),
    );
    let l2 = b.add_node(
        "ws:sym:cli/src/Core/CodeExplorer.Core/Common/Nodes/Layer2_Boundaries/ProjectNode.cs:Type:ProjectNode",
        NodeKind::Type,
        "ProjectNode",
        Some("cli/src/Core/CodeExplorer.Core/Common/Nodes/Layer2_Boundaries/ProjectNode.cs"),
        Some("cli/src/Core/CodeExplorer.Core/Common/Nodes/Layer2_Boundaries/ProjectNode.cs"),
        json!({
            "name": "ProjectNode"
        }),
    );
    b.add_edge(l1, l2, RelationshipKind::UsesType, None);

    let store = b.build_store(ws.path(), "graph_ontology_hierarchy.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let mut gate = make_gate(
        "SIG-P-B-005",
        "Ontology Layer Strict Hierarchy",
        "MATCH (src:Type)-[r:CALLS|USES_TYPE]->(tgt:Type) WHERE NOT src.is_test AND ((src.file_path CONTAINS 'Common/Nodes/Layer1_' AND (tgt.file_path CONTAINS 'Common/Nodes/Layer2_' OR tgt.file_path CONTAINS 'Common/Nodes/Layer3_' OR tgt.file_path CONTAINS 'Common/Nodes/Layer4_' OR tgt.file_path CONTAINS 'Common/Nodes/Layer5_')) OR (src.file_path CONTAINS 'Common/Nodes/Layer2_' AND (tgt.file_path CONTAINS 'Common/Nodes/Layer3_' OR tgt.file_path CONTAINS 'Common/Nodes/Layer4_' OR tgt.file_path CONTAINS 'Common/Nodes/Layer5_')) OR (src.file_path CONTAINS 'Common/Nodes/Layer3_' AND (tgt.file_path CONTAINS 'Common/Nodes/Layer4_' OR tgt.file_path CONTAINS 'Common/Nodes/Layer5_')) OR (src.file_path CONTAINS 'Common/Nodes/Layer4_' AND tgt.file_path CONTAINS 'Common/Nodes/Layer5_')) RETURN src, r, tgt",
    );
    gate.message = Some("Ontology layer violation: Lower layer model {src.name} references higher layer model {tgt.name}".to_owned());

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert_eq!(res.violations[0].symbol.as_deref(), Some("FileNode"));
    assert_eq!(res.violations[0].target.as_deref(), Some("ProjectNode"));
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("Lower layer model FileNode references higher layer model ProjectNode"))
    );
}

// 21. GateCheck_OntologyModelCohesion_DetectsUnauthorizedExternalNode
#[test]
fn gate_check_ontology_model_cohesion_detects_unauthorized_external_node() {
    let ws = TempWorkspace::new("ce_gate_onto_cohesion");
    let mut b = GraphSeedBuilder::new();
    let contract = b.add_node(
        "ws:sym:cli/src/Core/CodeExplorer.Core/Common/Nodes/IOntologyNode.cs:Type:IOntologyNode",
        NodeKind::Type,
        "IOntologyNode",
        Some("cli/src/Core/CodeExplorer.Core/Common/Nodes/IOntologyNode.cs"),
        Some("cli/src/Core/CodeExplorer.Core/Common/Nodes/IOntologyNode.cs"),
        json!({
            "name": "IOntologyNode"
        }),
    );
    let rogue = b.add_node(
        "ws:sym:cli/src/UI/CodeExplorer/RogueNode.cs:Type:RogueNode",
        NodeKind::Type,
        "RogueNode",
        Some("cli/src/UI/CodeExplorer/RogueNode.cs"),
        Some("cli/src/UI/CodeExplorer/RogueNode.cs"),
        json!({
            "name": "RogueNode"
        }),
    );
    b.add_edge(rogue, contract, RelationshipKind::Implements, None);

    let store = b.build_store(ws.path(), "graph_ontology_cohesion.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let mut gate = make_gate(
        "SIG-C-B-002",
        "Ontology Model Layer Cohesion and Isolation",
        "MATCH (src:Type)-[r:IMPLEMENTS|USES_TYPE]->(contract:Type) WHERE contract.name IN ['IOntologyNode', 'CompositeNode'] AND NOT src.is_test AND NOT coalesce(src.file_path, '') CONTAINS 'Common/Nodes/' AND NOT src.name IN ['IOntologyNode', 'CompositeNode', 'OntologyRegistry'] RETURN src, r, contract",
    );
    gate.message = Some("Ontology cohesion violation: Model {src.name} implements/uses ontology contract outside ontology layer".to_owned());

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert_eq!(res.violations[0].symbol.as_deref(), Some("RogueNode"));
    assert_eq!(res.violations[0].target.as_deref(), Some("IOntologyNode"));
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("implements/uses ontology contract outside"))
    );
}

// 22. GateCheck_DisallowStringlyTypedTaxonomies_DetectsStringPropertyEndingWithTypeKindCategory
#[test]
fn gate_check_disallow_stringly_typed_taxonomies_detects_string_property() {
    let ws = TempWorkspace::new("ce_gate_taxonomy");
    let mut b = GraphSeedBuilder::new();
    b.add_node(
        "ws:sym:src/Core/Model.cs:Member:TargetKind:10",
        NodeKind::Member,
        "TargetKind",
        None,
        Some("src/Core/Model.cs"),
        json!({
            "name": "TargetKind",
            "kind": "property",
            "data_type": "string",
            "file_path": "src/Core/Model.cs",
            "start_line": 10,
            "start_col": 12
        }),
    );
    b.add_node(
        "ws:sym:src/Core/Model.cs:Member:DependencyCategory:15",
        NodeKind::Member,
        "DependencyCategory",
        None,
        Some("src/Core/Model.cs"),
        json!({
            "name": "DependencyCategory",
            "kind": "property",
            "data_type": "DependencyCategory",
            "file_path": "src/Core/Model.cs",
            "start_line": 15,
            "start_col": 12
        }),
    );
    b.add_node(
        "ws:sym:src/Core/Model.cs:Member:Description:20",
        NodeKind::Member,
        "Description",
        None,
        Some("src/Core/Model.cs"),
        json!({
            "name": "Description",
            "kind": "property",
            "data_type": "string",
            "file_path": "src/Core/Model.cs",
            "start_line": 20,
            "start_col": 12
        }),
    );

    let store = b.build_store(ws.path(), "graph_taxonomy.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let gate = find_starter_gate("SIG-C-C-001");

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert_eq!(res.violations[0].symbol.as_deref(), Some("TargetKind"));
    assert_eq!(res.violations[0].target.as_deref(), Some("string"));
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("uses stringly-typed primitive string for taxonomy/classification"))
    );
}

// 23. FileGateRepository_SaveGateAsync_PersistsYamlAndReloadsCorrectly
#[test]
fn file_gate_repository_save_gate_persists_yaml_and_reloads_correctly() {
    let ws = TempWorkspace::new("ce_gate_save_del");
    let repo = FileGateRepository::new(ws.path());

    let gate = SemanticGate {
        id: "SIG-CUSTOM-001".to_owned(),
        name: "Custom Test Invariant Gate".to_owned(),
        category: GateCategory::Architectural,
        platform: "dotnet".to_owned(),
        scope: InvariantScope::Module,
        dimension: InvariantDimension::Boundaries,
        severity: GateSeverity::Warning,
        description: Some("Custom description for testing.".to_owned()),
        remediation: Some("Fix the custom issue.".to_owned()),
        message: None,
        target: None,
        thresholds: None,
        query: "MATCH (n:Type) RETURN n.path AS file, 1 AS line, n.name AS symbol, '' AS target, 'test message' AS message".to_owned(),
        ratchet: GateRatchetSettings {
            enabled: false,
            baseline: None,
        },
        parameters: BTreeMap::new(),
        source: "BuiltIn".to_owned(),
    };

    let saved_path = repo.save_gate(&gate, None).expect("save_gate");
    assert!(saved_path.ends_with("sig-custom-001.yaml"));

    let loaded = repo
        .get_gate_by_id("SIG-CUSTOM-001")
        .expect("get_gate_by_id")
        .expect("saved gate must load");
    assert_eq!(loaded.id, "SIG-CUSTOM-001");
    assert_eq!(loaded.name, "Custom Test Invariant Gate");
    assert_eq!(loaded.severity, GateSeverity::Warning);
    assert_eq!(loaded.platform, "dotnet");
    assert!(!loaded.ratchet.enabled);

    let deleted = repo.delete_gate("SIG-CUSTOM-001").expect("delete_gate");
    assert!(deleted);

    let after_delete = repo.get_gate_by_id("SIG-CUSTOM-001").expect("after delete");
    assert!(after_delete.is_none());
}

// 24. ParseViolations_ExtractsGraphNodesAndInterpolatesMessage
#[test]
fn parse_violations_extracts_graph_nodes_and_interpolates_message() {
    let columns = vec!["fn".to_owned(), "target".to_owned()];
    let rows = vec![vec![
        json!({
            "id": "ws:sym:src/handler.rs:Function:eval_distance",
            "kind": "Function",
            "properties": {
                "name": "eval_distance",
                "file_path": "src/handler.rs",
                "start_line": 42,
                "start_col": 5
            }
        }),
        json!({
            "id": "ws:sym:src/io.rs:Function:blocking_read",
            "kind": "Function",
            "properties": {
                "name": "blocking_read",
                "file_path": "src/io.rs",
                "start_line": 100
            }
        }),
    ]];

    let violations = parse_violations(
        "SIG-TEST-001",
        &columns,
        &rows,
        Some("Async function '{fn.name}' at {line}:{column} invokes blocking call '{target.name}'"),
        None,
    );

    assert_eq!(violations.len(), 1);
    let v = &violations[0];
    assert_eq!(v.file.as_deref(), Some("src/handler.rs"));
    assert_eq!(v.line, 42);
    assert_eq!(v.column, 5);
    assert_eq!(v.symbol.as_deref(), Some("eval_distance"));
    assert_eq!(v.target.as_deref(), Some("blocking_read"));
    assert_eq!(
        v.node_id.as_deref(),
        Some("ws:sym:src/handler.rs:Function:eval_distance")
    );
    assert_eq!(
        v.target_node_id.as_deref(),
        Some("ws:sym:src/io.rs:Function:blocking_read")
    );
    assert_eq!(v.location(), "src/handler.rs:42:5");
    assert_eq!(
        v.message.as_deref(),
        Some("Async function 'eval_distance' at 42:5 invokes blocking call 'blocking_read'")
    );
}

// 25. RatchetService_EvaluatesWarningAndErrorThresholds
#[test]
fn ratchet_service_evaluates_warning_and_error_thresholds() {
    let mut gate = make_gate("SIG-THRESH-001", "Threshold Invariant Gate", "RETURN 1");
    gate.thresholds = Some(GateThresholdSettings {
        warning: Some(2),
        error: Some(5),
    });

    // 1 violation < warning threshold (2) -> Passed
    let v1 = vec![make_violation(&gate.id, "A.cs", "A", "", "fp1")];
    assert_eq!(RatchetService::evaluate(&gate, &v1, None).status, GateCheckStatus::Passed);

    // 3 violations >= warning (2) and < error (5) -> Warning
    let v3 = vec![
        make_violation(&gate.id, "A.cs", "A", "", "fp1"),
        make_violation(&gate.id, "B.cs", "B", "", "fp2"),
        make_violation(&gate.id, "C.cs", "C", "", "fp3"),
    ];
    assert_eq!(RatchetService::evaluate(&gate, &v3, None).status, GateCheckStatus::Warning);

    // 6 violations >= error (5) -> FailedNew
    let v6 = vec![
        make_violation(&gate.id, "A.cs", "A", "", "fp1"),
        make_violation(&gate.id, "B.cs", "B", "", "fp2"),
        make_violation(&gate.id, "C.cs", "C", "", "fp3"),
        make_violation(&gate.id, "D.cs", "D", "", "fp4"),
        make_violation(&gate.id, "E.cs", "E", "", "fp5"),
        make_violation(&gate.id, "F.cs", "F", "", "fp6"),
    ];
    assert_eq!(RatchetService::evaluate(&gate, &v6, None).status, GateCheckStatus::FailedNew);
}

// 26. GateSerializer_RoundTripsThresholdsAndMessageTemplate
#[test]
fn gate_serializer_round_trips_thresholds_and_message_template() {
    let yaml = r#"
id: "SIG-YAML-001"
name: "YAML Threshold Gate"
category: "Rules"
platform: "rust"
scope: "Method"
dimension: "Rules"
severity: "Warning"
message: "Async function '{fn.name}' invokes blocking call: '{target.name}'"
thresholds:
  warning: 1
  error: 10
query: |
  MATCH (fn:Function)-[:CALLS]->(target)
  RETURN fn, target
"#;

    let gate = GateSerializer::deserialize_gate(yaml, "thresh.yaml").expect("deserialize");
    assert_eq!(gate.id, "SIG-YAML-001");
    assert_eq!(
        gate.message.as_deref(),
        Some("Async function '{fn.name}' invokes blocking call: '{target.name}'")
    );
    let thresh = gate.thresholds.as_ref().expect("thresholds present");
    assert_eq!(thresh.warning, Some(1));
    assert_eq!(thresh.error, Some(10));

    let serialized = GateSerializer::serialize_gate(&gate).expect("serialize");
    assert!(serialized.contains("warning: 1"));
    assert!(serialized.contains("error: 10"));
    assert!(serialized.contains("message:"));
}

// 27. ParseViolations_UnrollsMultiCallSiteEdgeAndInterpolatesTargetAndFallbacks
#[test]
fn parse_violations_unrolls_multi_call_site_edge_and_interpolates_target_and_fallbacks() {
    let columns = vec!["fn".to_owned(), "r".to_owned(), "target".to_owned()];
    let rows = vec![vec![
        json!({
            "id": "ws:sym:src/handler.rs:Function:process_batch",
            "kind": "Function",
            "properties": {
                "name": "process_batch",
                "path": "src/handler.rs",
                "start_line": 10,
                "start_col": 1
            }
        }),
        json!({
            "type": "CALLS",
            "source": "ws:sym:src/handler.rs:Function:process_batch",
            "target": "ws:sym:src/io.rs:Function:fs_sync",
            "properties": {
                "call_sites": ["15:4", "28:12"],
                "call_count": 2
            }
        }),
        json!({
            "id": "ws:sym:src/io.rs:Function:fs_sync",
            "kind": "Function",
            "properties": {
                "name": "fs_sync",
                "file_path": "src/io.rs",
                "start_line": 200
            }
        }),
    ]];

    let violations = parse_violations(
        "SIG-CALLSITES-001",
        &columns,
        &rows,
        Some("[{fn.label}] '{fn.full_name}' calls '{target.name}' at {line}:{column} (fallback: {fn.missing_prop|default_val})"),
        Some("{fn.name} -> {target.name}"),
    );

    assert_eq!(violations.len(), 2);

    assert_eq!(violations[0].file.as_deref(), Some("src/handler.rs"));
    assert_eq!(violations[0].line, 15);
    assert_eq!(violations[0].column, 4);
    assert_eq!(violations[0].symbol.as_deref(), Some("process_batch"));
    assert_eq!(violations[0].target.as_deref(), Some("process_batch -> fs_sync"));
    assert_eq!(
        violations[0].node_id.as_deref(),
        Some("ws:sym:src/handler.rs:Function:process_batch")
    );
    assert_eq!(
        violations[0].target_node_id.as_deref(),
        Some("ws:sym:src/io.rs:Function:fs_sync")
    );
    assert_eq!(
        violations[0].message.as_deref(),
        Some("[Function] 'process_batch' calls 'fs_sync' at 15:4 (fallback: default_val)")
    );

    assert_eq!(violations[1].file.as_deref(), Some("src/handler.rs"));
    assert_eq!(violations[1].line, 28);
    assert_eq!(violations[1].column, 12);
    assert_eq!(violations[1].symbol.as_deref(), Some("process_batch"));
    assert_eq!(violations[1].target.as_deref(), Some("process_batch -> fs_sync"));
    assert_eq!(
        violations[1].message.as_deref(),
        Some("[Function] 'process_batch' calls 'fs_sync' at 28:12 (fallback: default_val)")
    );

    // Distinct fingerprints per call-site occurrence so ratcheting tracks exact call count
    assert_ne!(violations[0].fingerprint, violations[1].fingerprint);
}

// 28. RatchetService_ErrorOnlyThreshold_TriggersImplicitWarning
#[test]
fn ratchet_service_error_only_threshold_triggers_implicit_warning() {
    let mut gate = make_gate("SIG-THRESH-ERR-ONLY", "Error-Only Threshold Gate", "RETURN 1");
    gate.thresholds = Some(GateThresholdSettings {
        warning: None,
        error: Some(5),
    });

    let v3 = vec![
        make_violation(&gate.id, "A.cs", "A", "", "fp1"),
        make_violation(&gate.id, "B.cs", "B", "", "fp2"),
        make_violation(&gate.id, "C.cs", "C", "", "fp3"),
    ];
    let res = RatchetService::evaluate(&gate, &v3, None);
    assert_eq!(res.status, GateCheckStatus::Warning);
}

// 29. SqliteGraphClient_MergesMultipleCallSitesOnSameEdgeAndUnrollsInGateCheck
#[test]
fn sqlite_graph_store_unrolls_multi_call_site_edge_in_gate_check() {
    let ws = TempWorkspace::new("ce_gate_callsites");
    let mut b = GraphSeedBuilder::new();
    let caller = b.add_node(
        "fn:caller",
        NodeKind::Function,
        "HandleRequest",
        Some("src/Controller.cs"),
        Some("src/Controller.cs"),
        json!({
            "name": "HandleRequest",
            "file_path": "src/Controller.cs",
            "start_line": 10,
            "start_col": 5
        }),
    );
    let callee = b.add_node(
        "fn:callee",
        NodeKind::Function,
        "LegacyHelper",
        Some("src/Legacy.cs"),
        Some("src/Legacy.cs"),
        json!({
            "name": "LegacyHelper",
            "file_path": "src/Legacy.cs",
            "start_line": 50,
            "start_col": 5
        }),
    );
    b.add_edge(
        caller,
        callee,
        RelationshipKind::Calls,
        Some(json!({ "call_sites": ["18:9", "34:13"], "call_count": 2 })),
    );

    let store = b.build_store(ws.path(), "graph_callsites.db");
    let engine = GateExecutionEngine::new(&store, ws.path());

    let mut gate = make_gate(
        "SIG-EDGE-CALLSITES",
        "No Calls To LegacyHelper",
        "MATCH (caller:Function)-[r:CALLS]->(callee:Function) WHERE callee.name = 'LegacyHelper' RETURN caller, r, callee",
    );
    gate.message =
        Some("Function {caller.name} calls forbidden {callee.name} at line {line}:{column}".to_owned());

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 2);
    assert_eq!(res.violations[0].line, 18);
    assert_eq!(res.violations[0].column, 9);
    assert_eq!(
        res.violations[0].message.as_deref(),
        Some("Function HandleRequest calls forbidden LegacyHelper at line 18:9")
    );
    assert_eq!(res.violations[1].line, 34);
    assert_eq!(res.violations[1].column, 13);
    assert_eq!(
        res.violations[1].message.as_deref(),
        Some("Function HandleRequest calls forbidden LegacyHelper at line 34:13")
    );
}

#[test]
fn all_starter_gates_compile_and_execute_against_graph_db_schema() {
    let ws = TempWorkspace::new("ce_gate_all_starter_compile");
    let store = GraphSeedBuilder::new().build_store(ws.path(), "empty.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let catalog = starter_gate_catalog();
    assert!(!catalog.is_empty(), "starter gate catalog must not be empty");

    for gate in &catalog {
        let res = engine.check_gate(gate);
        assert!(
            res.status != GateCheckStatus::Error && res.error_message.is_none(),
            "starter gate '{}' failed to compile/execute: {:?}",
            gate.id,
            res.error_message
        );
    }
}

#[test]
fn gate_sig_c_r_001_detects_god_class_with_omitted_is_test_and_excludes_tests() {
    let ws = TempWorkspace::new("ce_gate_cr001_defaults");
    let mut b = GraphSeedBuilder::new();
    // Production God Class with omitted is_test (compact v8 JSONB) and LOC > 1000
    b.add_node(
        "ws:t:god",
        NodeKind::Type,
        "GateStateManager",
        Some("src/gateStateManager.ts"),
        Some("src/gateStateManager.ts"),
        json!({ "kind": "class", "loc": 1200 }),
    );
    // Test class with LOC > 1000 must be excluded by `NOT t.is_test`
    b.add_node(
        "ws:t:test",
        NodeKind::Type,
        "GiantSuiteTests",
        Some("tests/GiantSuiteTests.ts"),
        Some("tests/GiantSuiteTests.ts"),
        json!({ "kind": "class", "loc": 1800, "is_test": true }),
    );
    // Small production class with 31 methods must be flagged via COUNT { ... }
    let busy = b.add_node(
        "ws:t:busy",
        NodeKind::Type,
        "BusyService",
        Some("src/busy.ts"),
        Some("src/busy.ts"),
        json!({ "kind": "struct", "loc": 200 }),
    );
    for i in 0..31 {
        let m = b.add_node(
            &format!("ws:fn:busy:{i}"),
            NodeKind::Function,
            &format!("Method{i}"),
            Some("src/busy.ts"),
            Some("src/busy.ts"),
            json!({ "loc": 5 }),
        );
        b.add_edge(busy, m, RelationshipKind::HasMethod, None);
    }

    let store = b.build_store(ws.path(), "sig_cr001.db");
    let engine = GateExecutionEngine::new(&store, ws.path());
    let gate = find_starter_gate("SIG-C-R-001");

    let res = engine.check_gate(&gate);
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    let mut symbols: Vec<String> = res
        .violations
        .iter()
        .filter_map(|v| v.symbol.clone())
        .collect();
    symbols.sort();
    assert_eq!(symbols, vec!["BusyService", "GateStateManager"]);
}
