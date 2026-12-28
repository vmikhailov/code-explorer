use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ce_gates::{
    GateCheckResult, GateCheckStatus, GateExecutionEngine, GateSerializer, SemanticGate,
};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::{GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};
use serde_json::json;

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

struct GraphSeed {
    nodes: Vec<OwnedNode>,
    edges: Vec<IndexedEdgeRecord>,
}

impl GraphSeed {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
        }
    }

    fn fn_node(&mut self, id: &str, name: &str, path: &str, is_test: bool) -> i64 {
        let nid = (self.nodes.len() + 1) as i64;
        let props = json!({
            "name": name,
            "path": path,
            "start_line": 10,
            "is_test": is_test
        });
        self.nodes.push(OwnedNode {
            nid,
            id: id.to_owned(),
            kind: NodeKind::Function,
            name: name.to_owned(),
            path: Some(path.to_owned()),
            file_path: Some(path.to_owned()),
            properties_json: props.to_string(),
        });
        nid
    }

    fn proj_node(&mut self, name: &str) -> i64 {
        let nid = (self.nodes.len() + 1) as i64;
        let path = format!("cli/{name}");
        let props = json!({
            "name": name,
            "path": path
        });
        self.nodes.push(OwnedNode {
            nid,
            id: format!("ws:p:{name}"),
            kind: NodeKind::Project,
            name: name.to_owned(),
            path: Some(path),
            file_path: None,
            properties_json: props.to_string(),
        });
        nid
    }

    fn edge(&mut self, from_nid: i64, to_nid: i64, kind: RelationshipKind) {
        self.edges.push(IndexedEdgeRecord {
            from_nid,
            to_nid,
            kind,
            properties_json: None,
        });
    }

    fn run_gate(&self, gate: &SemanticGate, ws: &Path, db_name: &str) -> GateCheckResult {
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
        let store: GraphStore = GraphStore::open_read_only(&db_path).expect("open GraphStore");
        let engine = GateExecutionEngine::new(&store, ws);
        engine.check_gate(gate)
    }
}

fn parser_project_isolation_gate() -> SemanticGate {
    GateSerializer::deserialize_gate(
        r#"
id: SIG-P-B-007
category: Architectural
platform: dotnet
scope: Module
dimension: Boundaries
name: Parser Plug-in Project Isolation
severity: Error
message: "Project dependency {p.name} -> {d.name} breaks the parser plug-in / Core-isolation contract"
query: |
  MATCH (p:Project)-[r:DEPENDS_ON]->(d:Project)
  WHERE d.name <> p.name
    AND (
      (p.name STARTS WITH 'CodeExplorer.Parsers.' AND p.name <> 'CodeExplorer.Parsers.Shared'
        AND d.name STARTS WITH 'CodeExplorer.Parsers.' AND d.name <> 'CodeExplorer.Parsers.Shared')
      OR (p.name IN ['CodeExplorer.Core', 'CodeExplorer.Cypher', 'CodeExplorer.TreeSitter', 'CodeExplorer.Parsers.Shared']
        AND ((d.name STARTS WITH 'CodeExplorer.Parsers.' AND d.name <> 'CodeExplorer.Parsers.Shared') OR d.name = 'CodeExplorer'))
      OR (p.name IN ['CodeExplorer.Cypher', 'CodeExplorer.TreeSitter'] AND d.name STARTS WITH 'CodeExplorer')
      OR (p.name = 'CodeExplorer.Core' AND d.name IN ['CodeExplorer.Storage', 'CodeExplorer.Indexing', 'CodeExplorer.Analysis', 'CodeExplorer.Gates', 'CodeExplorer.Server'])
      OR (p.name IN ['CodeExplorer.Storage', 'CodeExplorer.Indexing', 'CodeExplorer.Gates'] AND d.name IN ['CodeExplorer.Analysis', 'CodeExplorer.Server', 'CodeExplorer'])
      OR (p.name = 'CodeExplorer.Indexing' AND d.name = 'CodeExplorer.Storage')
    )
  RETURN p, r, d
ratchet:
  enabled: true
  baseline: baselines/SIG-P-B-007.json
"#,
        "BuiltIn",
    )
    .expect("parse SIG-P-B-007")
}

fn query_side_separation_gate() -> SemanticGate {
    GateSerializer::deserialize_gate(
        r#"
id: SIG-P-B-008
category: Architectural
platform: dotnet
scope: Module
dimension: Boundaries
name: Query-Side / Indexing-Pipeline Separation
severity: Warning
message: "Query-side service {src.name} depends on indexing-pipeline code {tgt.name} ({tgt.path})"
query: |
  MATCH (src:Function)-[r:CALLS]->(tgt:Function)
  WHERE src.path CONTAINS 'Analysis/Services/'
    AND (tgt.path CONTAINS 'Analysis/Layers/' OR tgt.path CONTAINS 'Analysis/Pipeline/')
    AND NOT tgt.name IN ['Push', 'Pop', 'Match', 'Select', 'Stop', 'Start', 'Clear', 'Add', 'Remove', 'Contains', 'Dispose', 'Close', 'Flush', 'Reset']
    AND NOT coalesce(src.is_test, false)
  RETURN src, r, tgt
ratchet:
  enabled: true
  baseline: baselines/SIG-P-B-008.json
"#,
        "BuiltIn",
    )
    .expect("parse SIG-P-B-008")
}

fn shared_file_single_read_gate() -> SemanticGate {
    GateSerializer::deserialize_gate(
        r#"
id: SIG-P-B-009
category: Architectural
platform: dotnet
scope: Module
dimension: Rules
name: "Shared File Parsers: Read Once"
severity: Error
message: "{caller.name} re-parses a file through the shared parser registry instead of consuming project enrichments"
query: |
  MATCH (caller:Function)-[r:CALLS]->(parse:Function)
  WHERE parse.name IN ['Parse', 'ParseFile']
    AND parse.path CONTAINS 'Parser/Shared/SharedFileParserRegistry'
    AND NOT caller.path CONTAINS 'SharedFileEnricher'
    AND NOT caller.path CONTAINS 'Parser/Shared/'
    AND NOT coalesce(caller.is_test, false)
  RETURN caller, r, parse
ratchet:
  enabled: false
"#,
        "BuiltIn",
    )
    .expect("parse SIG-P-B-009")
}

fn no_file_read_above_layer3_gate() -> SemanticGate {
    GateSerializer::deserialize_gate(
        r#"
id: SIG-P-B-011
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Pipeline IO Boundary: No File Reads Above Layer 3"
severity: Error
message: "Layer 4/5 function '{caller.name}' performs prohibited file/store read via '{target.name}' ({target.path})"
query: |
  MATCH (caller:Function)-[r:CALLS]->(target:Function)
  WHERE (caller.path CONTAINS 'Layer4_' OR caller.path CONTAINS 'Layer5_')
    AND NOT coalesce(caller.is_test, false)
    AND (
      target.path CONTAINS 'FileStreamReader'
      OR target.path CONTAINS 'PhysicalFileStore'
      OR target.path CONTAINS 'WorkspaceFileFilter'
      OR target.path CONTAINS 'SharedFileParserRegistry'
      OR target.name IN [
        'ReadTextOnce', 'ReadTextOnceAsync', 'ReadLinesOnce',
        'ReadAllText', 'ReadAllTextAsync',
        'ReadAllBytes', 'ReadAllBytesAsync',
        'ReadAllLines', 'ReadAllLinesAsync',
        'ReadLines', 'OpenRead', 'ReadSource',
        'ScanSourceTextForSchema',
        'StreamAndAnalyzeFileAsync',
        'EnumerateFiles', 'EnumerateCandidateFiles',
        'GetFiles', 'ParseFile'
      ]
    )
  RETURN caller, r, target
ratchet:
  enabled: false
"#,
        "BuiltIn",
    )
    .expect("parse SIG-P-B-011")
}

fn project_manifest_single_pass_ownership_gate() -> SemanticGate {
    GateSerializer::deserialize_gate(
        r#"
id: SIG-P-B-013
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: Project Manifest Single-Pass Ownership
severity: Error
message: "Layer 2 function '{caller.name}' reads files directly via '{target.name}' ({target.path}) instead of consuming ParsedProjectDescriptor"
query: |
  MATCH (caller:Function)-[r:CALLS]->(target:Function)
  WHERE caller.path CONTAINS 'Layer2_Boundaries'
    AND NOT caller.path CONTAINS 'SharedFileEnricher'
    AND NOT coalesce(caller.is_test, false)
    AND (
      target.path CONTAINS 'FileStreamReader'
      OR target.path CONTAINS 'PhysicalFileStore'
      OR target.name IN [
        'ReadTextOnce', 'ReadTextOnceAsync', 'ReadLinesOnce',
        'ReadAllText', 'ReadAllTextAsync',
        'ReadAllBytes', 'ReadAllBytesAsync',
        'ReadAllLines', 'ReadAllLinesAsync',
        'ReadLines', 'OpenRead',
        'StreamAndAnalyzeFileAsync'
      ]
    )
  RETURN caller, r, target
ratchet:
  enabled: false
"#,
        "BuiltIn",
    )
    .expect("parse SIG-P-B-013")
}

const L3: &str = "src/Analysis/Layers/Layer3_Syntactic/A.cs";
const L4: &str = "src/Analysis/Layers/Layer4_Semantic/B.cs";

fn pipeline_layer_order_gate() -> SemanticGate {
    GateSerializer::deserialize_gate(
        r#"
id: SIG-P-B-001
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: Pipeline Layer Strict Hierarchy
severity: Error
message: "Pipeline stage violation: {src.name} calls {tgt.name} declared in a higher-order layer"
query: |
  MATCH (src:Function)-[r:CALLS]->(tgt:Function)
  WHERE NOT src.is_test
    AND NOT tgt.name IN ['Push', 'Pop', 'Match', 'Select', 'Stop', 'Start', 'Clear', 'Add', 'Remove', 'Contains', 'Dispose', 'Close', 'Flush', 'Reset']
    AND (
      (src.file_path CONTAINS 'Layer1_Physical' AND (tgt.file_path CONTAINS 'Layer2_Boundaries' OR tgt.file_path CONTAINS 'Layer3_Syntactic' OR tgt.file_path CONTAINS 'Layer4_Semantic' OR tgt.file_path CONTAINS 'Layer5_Global'))
      OR (src.file_path CONTAINS 'Layer2_Boundaries' AND (tgt.file_path CONTAINS 'Layer3_Syntactic' OR tgt.file_path CONTAINS 'Layer4_Semantic' OR tgt.file_path CONTAINS 'Layer5_Global'))
      OR (src.file_path CONTAINS 'Layer3_Syntactic' AND (tgt.file_path CONTAINS 'Layer4_Semantic' OR tgt.file_path CONTAINS 'Layer5_Global'))
      OR (src.file_path CONTAINS 'Layer4_Semantic' AND tgt.file_path CONTAINS 'Layer5_Global')
    )
  RETURN src, r, tgt
ratchet:
  enabled: false
"#,
        "Test",
    )
    .expect("parse SIG-P-B-001")
}

// 1. PipelineLayerOrder_UpwardCall_Fails
#[test]
fn pipeline_layer_order_upward_call_fails() {
    let ws = TempWorkspace::new("ce_evo_pbo_up");
    let mut g = GraphSeed::new();
    let a = g.fn_node("a", "Parse", L3, false);
    let b = g.fn_node("b", "Resolve", L4, false);
    g.edge(a, b, RelationshipKind::Calls);

    let res = g.run_gate(&pipeline_layer_order_gate(), ws.path(), "up.db");
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
    assert!(
        res.violations[0]
            .message
            .as_deref()
            .is_some_and(|m| m.contains("higher-order layer"))
    );
}

// 2. PipelineLayerOrder_DownwardTestAndAmbiguousCalls_Pass
#[test]
fn pipeline_layer_order_downward_test_and_ambiguous_calls_pass() {
    let ws = TempWorkspace::new("ce_evo_pbo_down");
    let mut g = GraphSeed::new();
    let a = g.fn_node("a", "Parse", L3, false);
    let b = g.fn_node("b", "Resolve", L4, false);
    let c = g.fn_node("c", "Push", "src/Analysis/Layers/Layer5_Global/C.cs", false);
    let t = g.fn_node("t", "TestIt", L3, true);
    g.edge(b, a, RelationshipKind::Calls);
    g.edge(a, c, RelationshipKind::Calls);
    g.edge(t, b, RelationshipKind::Calls);

    let res = g.run_gate(&pipeline_layer_order_gate(), ws.path(), "down.db");
    assert_eq!(res.status, GateCheckStatus::Passed);
}

// 3. ParserProjectIsolation_SiblingParserDependency_Fails
#[test]
fn parser_project_isolation_sibling_parser_dependency_fails() {
    let ws = TempWorkspace::new("ce_evo_iso_sib");
    let mut g = GraphSeed::new();
    let java = g.proj_node("CodeExplorer.Parsers.Java");
    let android = g.proj_node("CodeExplorer.Parsers.Android");
    g.edge(java, android, RelationshipKind::DependsOn);

    let res = g.run_gate(&parser_project_isolation_gate(), ws.path(), "sib.db");
    assert_eq!(res.status, GateCheckStatus::FailedNew);
    assert_eq!(res.violations.len(), 1);
}

// 4. ParserProjectIsolation_CoreAndSharedDependencies_Pass
#[test]
fn parser_project_isolation_core_and_shared_dependencies_pass() {
    let ws = TempWorkspace::new("ce_evo_iso_pass");
    let mut g = GraphSeed::new();
    let java = g.proj_node("CodeExplorer.Parsers.Java");
    let core = g.proj_node("CodeExplorer.Core");
    let shared = g.proj_node("CodeExplorer.Parsers.Shared");
    let ts = g.proj_node("CodeExplorer.TreeSitter");
    g.edge(java, core, RelationshipKind::DependsOn);
    g.edge(java, shared, RelationshipKind::DependsOn);
    g.edge(shared, core, RelationshipKind::DependsOn);
    g.edge(shared, ts, RelationshipKind::DependsOn);

    let res = g.run_gate(&parser_project_isolation_gate(), ws.path(), "ok.db");
    assert_eq!(res.status, GateCheckStatus::Passed);
}

// 5. ParserProjectIsolation_CoreDependingOnParser_Fails
#[test]
fn parser_project_isolation_core_depending_on_parser_fails() {
    let ws = TempWorkspace::new("ce_evo_iso_core");
    let mut g = GraphSeed::new();
    let core = g.proj_node("CodeExplorer.Core");
    let go = g.proj_node("CodeExplorer.Parsers.Go");
    g.edge(core, go, RelationshipKind::DependsOn);

    let res = g.run_gate(&parser_project_isolation_gate(), ws.path(), "core.db");
    assert_eq!(res.status, GateCheckStatus::FailedNew);
}

// 6. QuerySideSeparation_ServiceCallingPipeline_Fails
#[test]
fn query_side_separation_service_calling_pipeline_fails() {
    let ws = TempWorkspace::new("ce_evo_qs_fail");
    let mut g = GraphSeed::new();
    let s = g.fn_node("s", "BuildView", "cli/src/Core/CodeExplorer.Core/Analysis/Services/View.cs", false);
    let l = g.fn_node("l", "CleanName", "cli/src/Core/CodeExplorer.Core/Analysis/Layers/Layer4_Semantic/E.cs", false);
    g.edge(s, l, RelationshipKind::Calls);

    let res = g.run_gate(&query_side_separation_gate(), ws.path(), "qs_fail.db");
    assert_eq!(res.status, GateCheckStatus::FailedNew);
}

// 7. QuerySideSeparation_ServiceCallingCommon_Passes
#[test]
fn query_side_separation_service_calling_common_passes() {
    let ws = TempWorkspace::new("ce_evo_qs_pass");
    let mut g = GraphSeed::new();
    let s = g.fn_node("s", "BuildView", "cli/src/Core/CodeExplorer.Core/Analysis/Services/View.cs", false);
    let c = g.fn_node("c", "CleanName", "cli/src/Core/CodeExplorer.Core/Common/Naming.cs", false);
    g.edge(s, c, RelationshipKind::Calls);

    let res = g.run_gate(&query_side_separation_gate(), ws.path(), "qs_pass.db");
    assert_eq!(res.status, GateCheckStatus::Passed);
}

// 8. SharedFileSingleRead_LaterLayerReparsing_FailsButEnricherPasses
#[test]
fn shared_file_single_read_later_layer_reparsing_fails_but_enricher_passes() {
    let ws = TempWorkspace::new("ce_evo_shared_read");
    let registry = "cli/src/Core/CodeExplorer.Core/Parser/Shared/SharedFileParserRegistry.cs";

    let mut g_ok = GraphSeed::new();
    let reg_ok = g_ok.fn_node("reg", "ParseFile", registry, false);
    let enr_ok = g_ok.fn_node("enr", "Enrich", "cli/src/Core/CodeExplorer.Core/Analysis/Layers/Layer2_Boundaries/SharedFileEnricher.cs", false);
    g_ok.fn_node("bad", "ReadEnv", L4, false);
    g_ok.edge(enr_ok, reg_ok, RelationshipKind::Calls);

    let ok = g_ok.run_gate(&shared_file_single_read_gate(), ws.path(), "shared_ok.db");
    assert_eq!(ok.status, GateCheckStatus::Passed);

    let mut g_bad = GraphSeed::new();
    let reg_bad = g_bad.fn_node("reg", "ParseFile", registry, false);
    let enr_bad = g_bad.fn_node("enr", "Enrich", "cli/src/Core/CodeExplorer.Core/Analysis/Layers/Layer2_Boundaries/SharedFileEnricher.cs", false);
    let bad_caller = g_bad.fn_node("bad", "ReadEnv", L4, false);
    g_bad.edge(enr_bad, reg_bad, RelationshipKind::Calls);
    g_bad.edge(bad_caller, reg_bad, RelationshipKind::Calls);

    let bad = g_bad.run_gate(&shared_file_single_read_gate(), ws.path(), "shared_bad.db");
    assert_eq!(bad.status, GateCheckStatus::FailedNew);
    assert_eq!(bad.violations.len(), 1);
}

// 9. NoFileReadAboveLayer3_Layer4Or5ReadingFile_FailsZeroTolerance
#[test]
fn no_file_read_above_layer3_layer4_or_5_reading_file_fails_zero_tolerance() {
    let ws = TempWorkspace::new("ce_evo_no_io_l45");
    let reader = "cli/src/Core/CodeExplorer.Core/Parser/FileStreamReader.cs";
    let l5 = "cli/src/Core/CodeExplorer.Analysis/Analysis/Layers/Layer5_Global/PostIndexAnalyzer.cs";

    let gate = no_file_read_above_layer3_gate();
    assert!(
        !gate.ratchet.enabled,
        "SIG-P-B-011 must have zero tolerance (no ratchet baseline)"
    );

    let mut g_ok = GraphSeed::new();
    let read_ok = g_ok.fn_node("read", "ReadTextOnce", reader, false);
    let l3_ok = g_ok.fn_node("l3Caller", "Parse", L3, false);
    g_ok.fn_node("l4Caller", "EnrichAsync", L4, false);
    g_ok.fn_node("l5Caller", "Consolidate", l5, false);
    g_ok.edge(l3_ok, read_ok, RelationshipKind::Calls);

    let ok = g_ok.run_gate(&gate, ws.path(), "io_ok.db");
    assert_eq!(ok.status, GateCheckStatus::Passed);

    let mut g_bad = GraphSeed::new();
    let read_bad = g_bad.fn_node("read", "ReadTextOnce", reader, false);
    let l3_bad = g_bad.fn_node("l3Caller", "Parse", L3, false);
    let l4_bad = g_bad.fn_node("l4Caller", "EnrichAsync", L4, false);
    let l5_bad = g_bad.fn_node("l5Caller", "Consolidate", l5, false);
    g_bad.edge(l3_bad, read_bad, RelationshipKind::Calls);
    g_bad.edge(l4_bad, read_bad, RelationshipKind::Calls);
    g_bad.edge(l5_bad, read_bad, RelationshipKind::Calls);

    let bad = g_bad.run_gate(&gate, ws.path(), "io_bad.db");
    assert_eq!(bad.status, GateCheckStatus::FailedNew);
    assert_eq!(bad.violations.len(), 2);
}

// 10. ProjectManifestSinglePassOwnership_Layer2ReadingManifestDirectly_FailsZeroTolerance
#[test]
fn project_manifest_single_pass_ownership_layer2_reading_manifest_directly_fails_zero_tolerance() {
    let ws = TempWorkspace::new("ce_evo_manifest_l2");
    let reader = "cli/src/Core/CodeExplorer.Core/Parser/FileStreamReader.cs";
    let l2_lifecycle = "cli/src/Core/CodeExplorer.Indexing/Analysis/Layers/Layer2_Boundaries/Layer2BoundariesAnalyzer.Lifecycle.cs";
    let l2_enricher = "cli/src/Core/CodeExplorer.Core/Parser/Shared/SharedFileEnricher.cs";
    let ts_parser = "cli/src/Parsers/CodeExplorer.Parsers.TypeScript/TypeScriptProjectParser.cs";

    let gate = project_manifest_single_pass_ownership_gate();
    assert_eq!(gate.id, "SIG-P-B-013");
    assert!(
        !gate.ratchet.enabled,
        "SIG-P-B-013 must have zero tolerance (no ratchet baseline)"
    );

    let mut g_ok = GraphSeed::new();
    let read_ok = g_ok.fn_node("read", "ReadTextOnce", reader, false);
    let stream_ok = g_ok.fn_node("stream", "StreamAndAnalyzeFileAsync", reader, false);
    let parser_ok = g_ok.fn_node("parserTryParse", "TryParse", ts_parser, false);
    let enr_ok = g_ok.fn_node("enricher", "EnrichAsync", l2_enricher, false);
    g_ok.fn_node("l2Violator", "PopulatePackageLifecycleAndEntryPoints", l2_lifecycle, false);
    g_ok.edge(parser_ok, read_ok, RelationshipKind::Calls);
    g_ok.edge(enr_ok, stream_ok, RelationshipKind::Calls);

    let ok = g_ok.run_gate(&gate, ws.path(), "manifest_ok.db");
    assert_eq!(ok.status, GateCheckStatus::Passed);

    let mut g_bad = GraphSeed::new();
    let read_bad = g_bad.fn_node("read", "ReadTextOnce", reader, false);
    let stream_bad = g_bad.fn_node("stream", "StreamAndAnalyzeFileAsync", reader, false);
    let parser_bad = g_bad.fn_node("parserTryParse", "TryParse", ts_parser, false);
    let enr_bad = g_bad.fn_node("enricher", "EnrichAsync", l2_enricher, false);
    let l2_viol = g_bad.fn_node("l2Violator", "PopulatePackageLifecycleAndEntryPoints", l2_lifecycle, false);
    g_bad.edge(parser_bad, read_bad, RelationshipKind::Calls);
    g_bad.edge(enr_bad, stream_bad, RelationshipKind::Calls);
    g_bad.edge(l2_viol, read_bad, RelationshipKind::Calls);

    let bad = g_bad.run_gate(&gate, ws.path(), "manifest_bad.db");
    assert_eq!(bad.status, GateCheckStatus::FailedNew);
    assert_eq!(bad.violations.len(), 1);
}
