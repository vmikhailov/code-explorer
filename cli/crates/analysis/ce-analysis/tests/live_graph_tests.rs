//! Live integration tests running against the monorepo `.codeexplorer/graph.db`.
//! Gracefully skips if the database file is not present on disk.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::collections::BTreeMap;
use std::path::Path;

use ce_analysis::{
    AnalysisService, DependencyScope, OutputFormat, format_report, to_json, to_yaml,
};
use ce_storage::GraphStore;

fn open_live_store() -> Option<GraphStore> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../.codeexplorer/graph.db");
    if !path.exists() {
        eprintln!("[skip] live graph.db not found at {}", path.display());
        return None;
    }
    Some(GraphStore::open_read_only(&path).expect("open live graph.db read-only"))
}

#[test]
fn live_architecture_map() {
    let Some(store) = open_live_store() else {
        return;
    };
    let svc = AnalysisService::new(&store);
    let report = svc.architecture_map(None).expect("architecture_map");
    assert!(
        report.stats.total_projects > 0,
        "expected projects in live graph.db"
    );
    assert!(
        report.stats.total_nodes > 1000,
        "expected >1000 nodes in live graph.db"
    );
    assert!(
        report.stats.total_files > 100,
        "expected >100 files in live graph.db"
    );

    let yaml = to_yaml(&report).expect("yaml");
    assert!(yaml.contains("total_projects:"));
    let json = to_json(&report).expect("json");
    assert!(json.contains("\"projects\""));

    // Filtered architecture map for a known project
    let first_proj = &report.projects[0].name;
    let filtered = svc
        .architecture_map(Some(first_proj))
        .expect("filtered architecture_map");
    assert!(
        filtered.projects.iter().any(|p| p.name == *first_proj),
        "filtered map should include {first_proj}"
    );
}

#[test]
fn live_project_dependencies() {
    let Some(store) = open_live_store() else {
        return;
    };
    let svc = AnalysisService::new(&store);

    let all_deps = svc
        .project_dependencies(None, DependencyScope::All, 50)
        .expect("project_dependencies all");
    assert!(all_deps.total_edges > 0, "expected dependency edges");
    assert!(!all_deps.edges.is_empty());

    let runtime_deps = svc
        .project_dependencies(None, DependencyScope::Runtime, 50)
        .expect("project_dependencies runtime");
    assert!(runtime_deps.total_edges <= all_deps.total_edges);

    let filtered = svc
        .project_dependencies(Some("ce-analysis"), DependencyScope::All, 50)
        .expect("project_dependencies filtered");
    assert!(
        !filtered.projects.is_empty(),
        "expected filtered project summary for ce-analysis"
    );
}

#[test]
fn live_find_symbol() {
    let Some(store) = open_live_store() else {
        return;
    };
    let svc = AnalysisService::new(&store);

    let res = svc
        .find_symbol("GraphStore", None, None, 20)
        .expect("find_symbol");
    assert!(
        res.total_matches > 0,
        "expected GraphStore matches in live graph.db"
    );
    assert!(
        res.matches
            .iter()
            .any(|m| m.name.contains("GraphStore"))
    );

    let formatted = format_report(&res, OutputFormat::Yaml).expect("format yaml");
    assert!(formatted.contains("GraphStore"));
}

#[test]
fn live_callers_and_call_chain() {
    let Some(store) = open_live_store() else {
        return;
    };
    let svc = AnalysisService::new(&store);

    // Pick a real CALLS edge from the live DB so the test is deterministic and never stale
    let sample = store
        .execute_sql(
            "SELECT fn1.name, fn2.name, fn1.id, fn2.id \
             FROM edges e \
             JOIN nodes fn1 ON e.from_id = fn1.nid \
             JOIN nodes fn2 ON e.to_id = fn2.nid \
             WHERE e.kind = 1 AND fn1.kind = 15 AND fn2.kind = 15 \
             AND fn1.nid != fn2.nid AND fn1.name IS NOT NULL AND fn2.name IS NOT NULL \
             AND fn1.name != '' AND fn2.name != '' \
             LIMIT 1",
            &BTreeMap::new(),
        )
        .expect("sample calls edge");

    assert!(!sample.is_empty(), "expected at least one CALLS edge");
    let start_id = sample.rows[0][2].as_str().unwrap();
    let end_id = sample.rows[0][3].as_str().unwrap();
    let end_name = sample.rows[0][1].as_str().unwrap();

    // 1. call_chain between known connected functions
    let chain_report = svc
        .call_chain(start_id, end_id, 4)
        .expect("call_chain");
    assert!(
        chain_report.chains_found >= 1,
        "expected at least one call chain from {start_id} to {end_id}"
    );
    assert_eq!(chain_report.chains[0].depth, 1);
    assert_eq!(chain_report.chains[0].nodes.len(), 2);

    // 2. callers of the callee
    let callers_report = svc
        .callers(end_id, true, 50)
        .expect("callers");
    assert!(
        callers_report.total_callers >= 1,
        "expected at least one caller for {end_name} ({end_id})"
    );
}

#[test]
fn live_code_impact_lineage_and_affected_tests() {
    let Some(store) = open_live_store() else {
        return;
    };
    let svc = AnalysisService::new(&store);

    // 5. analyze_code_impact
    let impact = svc
        .analyze_code_impact("GraphStore", 2, 100)
        .expect("analyze_code_impact");
    assert!(
        impact.total_dependents > 0,
        "expected dependents for GraphStore"
    );
    assert_ne!(impact.risk_level, "NONE");

    // 6. inspect_data_lineage (wildcard to test real tables if any exist)
    let lineage = svc
        .inspect_data_lineage("*")
        .expect("inspect_data_lineage");
    let _ = to_yaml(&lineage).expect("lineage yaml");

    // 7. affected_tests
    let tests = svc
        .affected_tests(&[], &["GraphStore"], 6)
        .expect("affected_tests");
    assert!(
        tests.changed_symbols_count > 0,
        "expected changed symbols for GraphStore"
    );
}
