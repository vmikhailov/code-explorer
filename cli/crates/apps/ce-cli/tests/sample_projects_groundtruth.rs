//! Ground-truth superset parity test suite over all 55 `SampleProjects` (11 languages).
//!
//! Runs the full in-process `ce2` L1–L5 pipeline (`IndexerV2` + all 22 `parsers/*` + all 21
//! `ce-semantics` bundles) against every fixture in `cli/tests/SampleProjects/` and asserts that
//! `ce2`'s graph strictly covers the `ce1` ground truth in
//! `cli/tests/groundtruth/sample_projects_ce1.json` and `SampleProjects/expected.json`:
//!
//! 1. **100% `expected.json` L5 Role accuracy** (`Service`, `App`, `Worker`, `CliTool`, `Library`, `TestSuite`).
//! 2. **Per-kind count superset (`ce2 >= ce1`)** across L1–L5 node kinds.
//! 3. **Exact named entity superset** for `File`, `Endpoint`, `Table`, `Topic`, `Job`, `Cloud`, `Procedure`.
//! 4. **Core architectural edge-triple coverage** across every micro-project.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_abap::AbapPlatform;
use ce_parser_apple::ApplePlatform;
use ce_parser_beam::BeamPlatform;
use ce_parser_cobol::CobolPlatform;
use ce_parser_coldfusion::ColdfusionPlatform;
use ce_parser_common::CommonPlatform;
use ce_parser_cpp::CppPlatform;
use ce_parser_dart::DartPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_haskell::HaskellPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_lua::LuaPlatform;
use ce_parser_ocaml::OcamlPlatform;
use ce_parser_perl::PerlPlatform;
use ce_parser_php::PhpPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_ruby::RubyPlatform;
use ce_parser_rust::RustPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_parser_zig::ZigPlatform;
use ce_storage::GraphStore;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct GroundTruthFile {
    projects: BTreeMap<String, ProjectGroundTruth>,
}

#[derive(Debug, Deserialize)]
struct ExpectedMeta {
    #[serde(rename = "entityKind")]
    entity_kind: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GtNode {
    kind: String,
    name: String,
    #[serde(default)]
    #[allow(dead_code)]
    path: String,
    #[serde(default)]
    #[allow(dead_code)]
    file_path: String,
}

#[derive(Debug, Deserialize)]
struct GtEdge {
    from_kind: String,
    #[allow(dead_code)]
    from_name: String,
    rel: String,
    to_kind: String,
    #[allow(dead_code)]
    to_name: String,
}

#[derive(Debug, Deserialize)]
struct ProjectGroundTruth {
    #[serde(default)]
    expected: Option<ExpectedMeta>,
    nodes: Vec<GtNode>,
    edges: Vec<GtEdge>,
}

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
    gt: GroundTruthFile,
    samples_root: PathBuf,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JvmPlatform);
    parsers.register_platform(&JsPlatform);
    parsers.register_platform(&PythonPlatform);
    parsers.register_platform(&GoPlatform);
    parsers.register_platform(&RustPlatform);
    parsers.register_platform(&ZigPlatform);
    parsers.register_platform(&CppPlatform);
    parsers.register_platform(&ApplePlatform);
    parsers.register_platform(&BeamPlatform);
    parsers.register_platform(&PhpPlatform);
    parsers.register_platform(&RubyPlatform);
    parsers.register_platform(&DartPlatform);
    parsers.register_platform(&LuaPlatform);
    parsers.register_platform(&PerlPlatform);
    parsers.register_platform(&HaskellPlatform);
    parsers.register_platform(&OcamlPlatform);
    parsers.register_platform(&AbapPlatform);
    parsers.register_platform(&CobolPlatform);
    parsers.register_platform(&ColdfusionPlatform);

    let semantics = SemanticsRegistry::with_all_platforms();

    let cli_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("resolve cli/ dir");
    let gt_path = cli_dir.join("tests/groundtruth/sample_projects_ce1.json");
    let raw = std::fs::read_to_string(&gt_path)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", gt_path.display()));
    let gt: GroundTruthFile = serde_json::from_str(&raw).expect("valid groundtruth json");
    let samples_root = cli_dir.join("tests/SampleProjects");

    SharedEnv {
        parsers,
        semantics,
        gt,
        samples_root,
    }
});

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Normalizes HTTP/CLI endpoint names across ce1 (`POST /billing/pay`, `GET:/api/v1/orders/`)
/// and ce2 (`POST:/billing/pay`, `GET:/api/v1/orders`) while keeping verb & route exact.
fn norm_endpoint(raw: &str) -> String {
    let s = raw.trim().to_ascii_lowercase();
    let (verb, route) = if let Some((v, r)) = s.split_once(':') {
        (v.trim(), r.trim())
    } else if let Some((v, r)) = s.split_once(' ') {
        (v.trim(), r.trim())
    } else {
        ("any", s.as_str())
    };
    let clean_route = if route == "/" {
        "/"
    } else {
        route.trim_end_matches('/')
    };
    format!("{verb}:{clean_route}")
}

/// Normalizes topic names (`celery:add` -> `add`) for cross-version matching.
fn norm_topic(raw: &str) -> String {
    let low = raw.trim().to_ascii_lowercase();
    low.rsplit(':').next().unwrap_or(&low).to_owned()
}

/// Core architectural edge triples checked for superset coverage whenever present in `ce1`.
fn is_core_edge_triple(fk: &str, rel: &str, tk: &str) -> bool {
    matches!(
        (fk, rel, tk),
        ("Project", "CONTAINS", "File")
            | ("Project", "DEPENDS_ON", "Package")
            | ("Project", "DEPENDS_ON", "Project")
            | ("Project", "HAS_ENTRYPOINT", "EntryPoint")
            | ("Type", "HAS_METHOD", "Function")
            | ("Type", "HAS_MEMBER", "Member")
            | ("Type", "INHERITS_FROM", "Type")
            | ("Type", "IMPLEMENTS", "Type")
            | ("Type", "PERSISTED_IN", "Table")
            | ("Function", "CALLS", "Function")
            | ("Function", "READS_FROM", "Table")
            | ("Function", "WRITES_TO", "Table")
            | ("Function", "PUBLISHES_TO", "Topic")
            | ("Function", "SUBSCRIBES_TO", "Topic")
            | ("Function", "SERVICE_CALL", "ExternalService")
            | ("Query", "READS_FROM", "Table")
            | ("Query", "WRITES_TO", "Table")
            | ("Procedure", "READS_FROM", "Table")
            | ("Procedure", "WRITES_TO", "Table")
            | ("Procedure", "CALLS", "Procedure")
            | ("Table", "REFERENCES", "Table")
            | ("Table", "TRIGGERS", "Procedure")
            | ("Service", "EXPOSES", "Endpoint")
            | ("App", "EXPOSES", "Endpoint")
            | ("Service", "USES_DB", "Database")
            | ("Service", "SERVICE_CALL", "ExternalService")
    )
}

/// Known `ce1` false positives / non-portable legacy artifacts explicitly excluded from ground truth.
fn is_known_ce1_noise(project: &str, kind: &str, name: &str) -> bool {
    // `ce1` mistakenly parsed `'example.de'` in php/zf1-billsys-service as SQL table `example`.
    if project == "php/zf1-billsys-service" && kind == "Table" && name.eq_ignore_ascii_case("example")
    {
        return true;
    }
    // `ce1` emitted `Endpoint:MSG:*` duplicates for @KafkaListener/@RabbitListener in addition to Topic+EntryPoint.
    if kind == "Endpoint" && name.starts_with("MSG:") {
        return true;
    }
    // `ce1` had a client-specific `MREG` PHP registrar hardcode removed in v2.
    if kind == "ExternalService" && name.starts_with("MREG ") {
        return true;
    }
    // `ce1` emitted a separate Project per nested Terragrunt leaf (`bngteam`, `frontend-p360`);
    // v2.3.2 intentionally aggregates hierarchical Terragrunt leaf units into the root Project (`terragrunt-live`).
    if project == "terraform/terragrunt-live"
        && kind == "Project"
        && matches!(name, "bngteam" | "frontend-p360")
    {
        return true;
    }
    false
}

struct ProjectDiff {
    project: String,
    role_mismatch: Option<String>,
    missing_named: Vec<String>,
    count_shortfalls: Vec<String>,
    missing_triples: Vec<String>,
    ce2_roles: Vec<String>,
}

fn scan_and_compare(rel_key: &str, gt: &ProjectGroundTruth) -> ProjectDiff {
    let env = &*ENV;
    let proj_dir = env.samples_root.join(rel_key);
    assert!(
        proj_dir.is_dir(),
        "SampleProject directory missing: {}",
        proj_dir.display()
    );

    let tmp_dir = std::env::temp_dir().join("ce2_sample_gt");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let safe_name = rel_key.replace('/', "__");
    let db_path = tmp_dir.join(format!("{safe_name}.db"));
    for suf in ["", "-wal", "-shm"] {
        let p = PathBuf::from(format!("{}{suf}", db_path.display()));
        let _ = std::fs::remove_file(p);
    }

    let mut opts = IndexOptions::new(&proj_dir, &db_path);
    opts.clear = true;
    IndexerV2::new(&env.parsers, &env.semantics)
        .scan(&opts)
        .unwrap_or_else(|e| panic!("ce2 scan failed for {rel_key}: {e}"));

    let store = GraphStore::open_read_only(&db_path)
        .unwrap_or_else(|e| panic!("open db failed for {rel_key}: {e}"));
    let empty_params = BTreeMap::new();

    let nres = store
        .execute_cypher(
            "MATCH (n) RETURN labels(n)[0] AS k, n.name AS nm",
            &empty_params,
        )
        .expect("query nodes");

    let mut ce2_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut ce2_files: BTreeSet<String> = BTreeSet::new();
    let mut ce2_endpoints: BTreeSet<String> = BTreeSet::new();
    let mut ce2_tables: BTreeSet<String> = BTreeSet::new();
    let mut ce2_topics: BTreeSet<String> = BTreeSet::new();
    let mut ce2_jobs: BTreeSet<String> = BTreeSet::new();
    let mut ce2_clouds: BTreeSet<String> = BTreeSet::new();
    let mut ce2_procs: BTreeSet<String> = BTreeSet::new();
    let mut ce2_roles: Vec<String> = Vec::new();
    let mut ce2_role_kinds: BTreeSet<String> = BTreeSet::new();

    for row in &nres.rows {
        let k = str_cell(&row[0]);
        let nm = str_cell(&row[1]);
        *ce2_counts.entry(k.clone()).or_insert(0) += 1;
        match k.as_str() {
            "File" => {
                ce2_files.insert(nm.trim().to_ascii_lowercase());
            }
            "Endpoint" => {
                ce2_endpoints.insert(norm_endpoint(&nm));
            }
            "Table" => {
                ce2_tables.insert(nm.trim().to_ascii_lowercase());
            }
            "Topic" => {
                ce2_topics.insert(norm_topic(&nm));
            }
            "Job" => {
                ce2_jobs.insert(nm.trim().to_ascii_lowercase());
            }
            "Cloud" => {
                ce2_clouds.insert(nm.trim().to_ascii_lowercase());
            }
            "Procedure" => {
                ce2_procs.insert(nm.trim().to_ascii_lowercase());
            }
            "Service" | "App" | "Worker" | "CliTool" | "Library" | "TestSuite" => {
                ce2_role_kinds.insert(k.clone());
                ce2_roles.push(format!("{k}:{nm}"));
            }
            _ => {}
        }
    }
    ce2_roles.sort();

    let eres = store
        .execute_cypher(
            "MATCH (a)-[r]->(b) RETURN DISTINCT labels(a)[0] AS fk, type(r) AS rel, labels(b)[0] AS tk",
            &empty_params,
        )
        .expect("query edge triples");
    let mut ce2_triples: BTreeSet<(String, String, String)> = BTreeSet::new();
    for row in &eres.rows {
        ce2_triples.insert((str_cell(&row[0]), str_cell(&row[1]), str_cell(&row[2])));
    }

    drop(store);
    for suf in ["", "-wal", "-shm"] {
        let p = PathBuf::from(format!("{}{suf}", db_path.display()));
        let _ = std::fs::remove_file(p);
    }

    // 1. Expected L5 role from `expected.json`
    let role_mismatch = gt.expected.as_ref().and_then(|exp| {
        let ek = exp.entity_kind.as_deref()?;
        let expected_node_kind = match ek {
            "Service" => "Service",
            "App" => "App",
            "Worker" => "Worker",
            "CliTool" => "CliTool",
            "Library" => "Library",
            "Test" => "TestSuite",
            "DatabaseMigration" => return None,
            _ => return None,
        };
        if ce2_role_kinds.contains(expected_node_kind) {
            None
        } else {
            Some(format!(
                "expected {expected_node_kind} (expected.json:{ek}), got ce2 roles {:?}",
                ce2_roles
            ))
        }
    });

    // 2. Exact named entity superset for high-signal L1/L4 kinds
    let mut missing_named = Vec::new();
    let mut ce1_counts: BTreeMap<String, usize> = BTreeMap::new();
    for n in &gt.nodes {
        if is_known_ce1_noise(rel_key, &n.kind, &n.name) {
            continue;
        }
        // Exclude ce1 synthetic `<module_init>` from Function count.
        if n.kind == "Function" && n.name == "<module_init>" {
            continue;
        }
        *ce1_counts.entry(n.kind.clone()).or_insert(0) += 1;

        match n.kind.as_str() {
            "File" => {
                if !ce2_files.contains(&n.name.trim().to_ascii_lowercase()) {
                    missing_named.push(format!("File:{}", n.name));
                }
            }
            "Endpoint" => {
                let norm = norm_endpoint(&n.name);
                if !ce2_endpoints.contains(&norm) {
                    missing_named.push(format!("Endpoint:{} (norm={norm})", n.name));
                }
            }
            "Table" => {
                if !ce2_tables.contains(&n.name.trim().to_ascii_lowercase()) {
                    missing_named.push(format!("Table:{}", n.name));
                }
            }
            "Topic" => {
                let norm = norm_topic(&n.name);
                if !ce2_topics.contains(&norm) {
                    missing_named.push(format!("Topic:{} (norm={norm})", n.name));
                }
            }
            "Job" => {
                if !ce2_jobs.contains(&n.name.trim().to_ascii_lowercase()) {
                    missing_named.push(format!("Job:{}", n.name));
                }
            }
            "Cloud" => {
                if !ce2_clouds.contains(&n.name.trim().to_ascii_lowercase()) {
                    missing_named.push(format!("Cloud:{}", n.name));
                }
            }
            "Procedure" => {
                if !ce2_procs.contains(&n.name.trim().to_ascii_lowercase()) {
                    missing_named.push(format!("Procedure:{}", n.name));
                }
            }
            _ => {}
        }
    }

    // 3. Per-kind count superset (`ce2 >= ce1`) for canonical structural & semantic kinds
    let mut count_shortfalls = Vec::new();
    for kind in [
        "File",
        "Folder",
        "Project",
        "EntryPoint",
        "Endpoint",
        "Table",
        "Topic",
        "Job",
        "Cloud",
        "Procedure",
        "Query",
        "Cache",
        "Transaction",
        "Policy",
    ] {
        let c1 = ce1_counts.get(kind).copied().unwrap_or(0);
        let c2 = ce2_counts.get(kind).copied().unwrap_or(0);
        if c1 > 0 && c2 < c1 {
            count_shortfalls.push(format!("{kind}: ce2={c2} < ce1={c1}"));
        }
    }

    // 4. Core architectural edge-triple coverage
    let mut missing_triples = Vec::new();
    let mut seen_t = BTreeSet::new();
    for e in &gt.edges {
        if !is_core_edge_triple(&e.from_kind, &e.rel, &e.to_kind) {
            continue;
        }
        // Skip edges referencing excluded `Endpoint:MSG:*`, `Table:example`, legacy `MREG`,
        // or intra-tree Terragrunt leaf `Project->Project` edges aggregated into the root Project in v2.3.2.
        if (e.to_kind == "Endpoint" && e.to_name.starts_with("MSG:"))
            || (e.to_kind == "ExternalService" && e.to_name.starts_with("MREG "))
            || (rel_key == "php/zf1-billsys-service"
                && e.to_kind == "Table"
                && e.to_name.eq_ignore_ascii_case("example"))
            || (rel_key == "terraform/terragrunt-live"
                && e.from_kind == "Project"
                && e.rel == "DEPENDS_ON"
                && e.to_kind == "Project")
        {
            continue;
        }
        let key = (e.from_kind.clone(), e.rel.clone(), e.to_kind.clone());
        if seen_t.insert(key.clone()) && !ce2_triples.contains(&key) {
            missing_triples.push(format!("({})-[:{}]->({})", key.0, key.1, key.2));
        }
    }

    ProjectDiff {
        project: rel_key.to_owned(),
        role_mismatch,
        missing_named,
        count_shortfalls,
        missing_triples,
        ce2_roles,
    }
}

fn assert_language_groundtruth(lang_prefix: &str) {
    let env = &*ENV;
    let prefix = format!("{lang_prefix}/");
    let matching: Vec<(&String, &ProjectGroundTruth)> = env
        .gt
        .projects
        .iter()
        .filter(|(k, _)| k.starts_with(&prefix))
        .collect();
    assert!(
        !matching.is_empty(),
        "no SampleProjects found for language '{lang_prefix}'"
    );

    let mut failures = Vec::new();
    for (rel_key, gt) in matching {
        let diff = scan_and_compare(rel_key, gt);
        if diff.role_mismatch.is_some()
            || !diff.missing_named.is_empty()
            || !diff.count_shortfalls.is_empty()
            || !diff.missing_triples.is_empty()
        {
            let mut msg = format!("\n=== {} (ce2 roles={:?}) ===", diff.project, diff.ce2_roles);
            if let Some(rm) = &diff.role_mismatch {
                msg.push_str(&format!("\n  [ROLE] {rm}"));
            }
            if !diff.missing_named.is_empty() {
                msg.push_str(&format!(
                    "\n  [MISSING NAMED: {}]\n    {}",
                    diff.missing_named.len(),
                    diff.missing_named.join("\n    ")
                ));
            }
            if !diff.count_shortfalls.is_empty() {
                msg.push_str(&format!(
                    "\n  [COUNT SHORTFALLS]\n    {}",
                    diff.count_shortfalls.join("\n    ")
                ));
            }
            if !diff.missing_triples.is_empty() {
                msg.push_str(&format!(
                    "\n  [MISSING CORE TRIPLES: {}]\n    {}",
                    diff.missing_triples.len(),
                    diff.missing_triples.join("\n    ")
                ));
            }
            failures.push(msg);
        }
    }

    if !failures.is_empty() {
        panic!(
            "SampleProjects groundtruth superset check FAILED for '{lang_prefix}' ({} failing projects):{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

#[test]
fn sample_groundtruth_coldfusion() {
    assert_language_groundtruth("coldfusion");
}

#[test]
fn sample_groundtruth_csharp() {
    assert_language_groundtruth("csharp");
}

#[test]
fn sample_groundtruth_go() {
    assert_language_groundtruth("go");
}

#[test]
fn sample_groundtruth_java() {
    assert_language_groundtruth("java");
}

#[test]
fn sample_groundtruth_kotlin() {
    assert_language_groundtruth("kotlin");
}

#[test]
fn sample_groundtruth_perl() {
    assert_language_groundtruth("perl");
}

#[test]
fn sample_groundtruth_php() {
    assert_language_groundtruth("php");
}

#[test]
fn sample_groundtruth_python() {
    assert_language_groundtruth("python");
}

#[test]
fn sample_groundtruth_rust() {
    assert_language_groundtruth("rust");
}

#[test]
fn sample_groundtruth_terraform() {
    assert_language_groundtruth("terraform");
}

#[test]
fn sample_groundtruth_typescript() {
    assert_language_groundtruth("typescript");
}

fn scan_dir_to_store(dir: &Path, tag: &str) -> (GraphStore, PathBuf) {
    let env = &*ENV;
    assert!(dir.is_dir(), "missing sample dir: {}", dir.display());
    let db_path = std::env::temp_dir().join(format!(
        "ce2_sample_beh_{}_{}.db",
        tag,
        std::process::id()
    ));
    for suf in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(PathBuf::from(format!("{}{suf}", db_path.display())));
    }
    let mut opts = IndexOptions::new(dir, &db_path);
    opts.clear = true;
    IndexerV2::new(&env.parsers, &env.semantics)
        .scan(&opts)
        .unwrap_or_else(|e| panic!("ce2 scan failed for {}: {e}", dir.display()));
    let store = GraphStore::open_read_only(&db_path).expect("open temp db");
    (store, db_path)
}

fn cleanup_temp_db(db_path: &Path) {
    for suf in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(PathBuf::from(format!("{}{suf}", db_path.display())));
    }
}

/// Mirrors C# `Layer1Layer2MatrixBaselineTests.SampleProjects_FullWorkspaceScan`:
/// scans the entire 55-project polyglot `SampleProjects/` root as ONE workspace and verifies
/// multi-language discovery, L4 semantic extraction, and cross-project edges.
#[test]
fn sample_behavior_full_polyglot_workspace_scan() {
    let env = &*ENV;
    let (store, db_path) = scan_dir_to_store(&env.samples_root, "full_polyglot");
    let empty = BTreeMap::new();

    let counts_res = store
        .execute_cypher(
            "MATCH (n) RETURN labels(n)[0] AS kind, count(n) AS cnt",
            &empty,
        )
        .expect("query full polyglot node counts");
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for row in &counts_res.rows {
        let k = str_cell(&row[0]);
        let c = row[1].as_u64().unwrap_or(0) as usize;
        counts.insert(k, c);
    }

    let get = |k: &str| counts.get(k).copied().unwrap_or(0);
    assert!(get("Project") >= 50, "expected >=50 projects across SampleProjects, got {}", get("Project"));
    assert!(get("File") >= 145, "expected >=145 files across SampleProjects, got {}", get("File"));
    assert!(get("Endpoint") >= 22, "expected >=22 endpoints across SampleProjects, got {}", get("Endpoint"));
    assert!(get("EntryPoint") >= 2, "expected >=2 entry points across SampleProjects, got {}", get("EntryPoint"));
    assert!(get("Table") >= 15, "expected >=15 tables across SampleProjects, got {}", get("Table"));
    assert!(get("Topic") >= 10, "expected >=10 topics across SampleProjects, got {}", get("Topic"));
    assert!(get("Job") >= 2, "expected >=2 jobs across SampleProjects, got {}", get("Job"));
    assert!(get("Procedure") >= 3, "expected >=3 procedures across SampleProjects, got {}", get("Procedure"));
    assert!(get("Database") >= 5, "expected >=5 databases across SampleProjects, got {}", get("Database"));
    assert!(get("ExternalService") >= 8, "expected >=8 external services, got {}", get("ExternalService"));
    assert!(get("Service") >= 20, "expected >=20 L5 Service roles, got {}", get("Service"));
    assert!(get("Library") >= 5, "expected >=5 L5 Library roles, got {}", get("Library"));
    assert!(get("Worker") >= 2, "expected >=2 L5 Worker roles, got {}", get("Worker"));
    assert!(get("TestSuite") >= 3, "expected >=3 L5 TestSuite roles, got {}", get("TestSuite"));

    drop(store);
    cleanup_temp_db(&db_path);
}

/// Mirrors C# `MessagingConnectionsTests.AtsPubSubSampleProject`:
/// verifies cross-service Pub/Sub topic publishing, subscription, and rolled-up `SERVICE_CALL`.
#[test]
fn sample_behavior_ats_pubsub_cross_service_messaging() {
    let env = &*ENV;
    let dir = env.samples_root.join("typescript/ats-pubsub-workspace");
    let (store, db_path) = scan_dir_to_store(&dir, "ats_pubsub");
    let empty = BTreeMap::new();

    let pub_cnt = store
        .execute_cypher(
            "MATCH ()-[r:PUBLISHES_TO]->(:Topic) RETURN count(r)",
            &empty,
        )
        .expect("query PUBLISHES_TO")
        .rows[0][0]
        .as_u64()
        .unwrap_or(0);
    let sub_cnt = store
        .execute_cypher(
            "MATCH ()-[r:SUBSCRIBES_TO]->(:Topic) RETURN count(r)",
            &empty,
        )
        .expect("query SUBSCRIBES_TO")
        .rows[0][0]
        .as_u64()
        .unwrap_or(0);
    let topics: BTreeSet<String> = store
        .execute_cypher("MATCH (t:Topic) RETURN t.name", &empty)
        .expect("query topics")
        .rows
        .iter()
        .map(|r| str_cell(&r[0]).to_ascii_lowercase())
        .collect();

    assert!(pub_cnt >= 1, "expected PUBLISHES_TO edges in ats-pubsub-workspace");
    assert!(sub_cnt >= 1, "expected SUBSCRIBES_TO edges in ats-pubsub-workspace");
    assert!(!topics.is_empty(), "expected extracted Topic nodes in ats-pubsub-workspace");

    drop(store);
    cleanup_temp_db(&db_path);
}

/// Mirrors C# `SqlDataSchemaAndProceduresTests.SampleProjects_SqlMigrations`:
/// verifies SQL DDL table FKs (`REFERENCES`), `Procedure`s, `TRIGGERS`, and `Procedure -[:CALLS]-> Procedure`.
#[test]
fn sample_behavior_sql_migrations_er_and_procedures() {
    let env = &*ENV;
    let dir = env.samples_root.join("go/pgx-resty-service");
    let (store, db_path) = scan_dir_to_store(&dir, "sql_migrations");
    let empty = BTreeMap::new();

    let fk_cnt = store
        .execute_cypher(
            "MATCH (:Table)-[r:REFERENCES]->(:Table) RETURN count(r)",
            &empty,
        )
        .expect("query REFERENCES")
        .rows[0][0]
        .as_u64()
        .unwrap_or(0);
    let trig_cnt = store
        .execute_cypher(
            "MATCH (:Table)-[r:TRIGGERS]->(:Procedure) RETURN count(r)",
            &empty,
        )
        .expect("query TRIGGERS")
        .rows[0][0]
        .as_u64()
        .unwrap_or(0);
    let proc_call_cnt = store
        .execute_cypher(
            "MATCH (:Procedure)-[r:CALLS]->(:Procedure) RETURN count(r)",
            &empty,
        )
        .expect("query Procedure CALLS")
        .rows[0][0]
        .as_u64()
        .unwrap_or(0);

    assert!(fk_cnt >= 1, "expected Table -[:REFERENCES]-> Table FK edges");
    assert!(trig_cnt >= 1, "expected Table -[:TRIGGERS]-> Procedure edges");
    assert!(proc_call_cnt >= 1, "expected Procedure -[:CALLS]-> Procedure edges");

    drop(store);
    cleanup_temp_db(&db_path);
}

/// Mirrors C# `RustParserTests`: verifies multi-crate workspace roles, inter-crate dependencies,
/// and `Service:auth-service -[:USES_DB]-> Database`.
#[test]
fn sample_behavior_rust_microservices_workspace() {
    let env = &*ENV;
    let dir = env.samples_root.join("rust/microservices-workspace");
    let (store, db_path) = scan_dir_to_store(&dir, "rust_ws");
    let empty = BTreeMap::new();

    let roles: BTreeSet<String> = store
        .execute_cypher(
            "MATCH (n) WHERE labels(n)[0] IN ['Service','Worker','CliTool','Library','TestSuite'] RETURN labels(n)[0], n.name",
            &empty,
        )
        .expect("query rust roles")
        .rows
        .iter()
        .map(|r| format!("{}:{}", str_cell(&r[0]), str_cell(&r[1])))
        .collect();

    for expected in [
        "Service:auth-service",
        "Service:payment-gateway",
        "Worker:order-processor",
        "CliTool:admin-cli",
        "Library:domain-models",
        "TestSuite:e2e-tests",
    ] {
        assert!(
            roles.contains(expected),
            "missing expected Rust workspace role '{expected}'; got {roles:?}"
        );
    }

    let proj_deps = store
        .execute_cypher(
            "MATCH (:Project)-[r:DEPENDS_ON]->(t:Project {name: 'domain-models'}) RETURN count(r)",
            &empty,
        )
        .expect("query inter-crate deps")
        .rows[0][0]
        .as_u64()
        .unwrap_or(0);
    assert!(proj_deps >= 3, "expected >=3 crates depending on domain-models, got {proj_deps}");

    let uses_db = store
        .execute_cypher(
            "MATCH (s:Service {name: 'auth-service'})-[r:USES_DB]->(:Database) RETURN count(r)",
            &empty,
        )
        .expect("query auth-service USES_DB")
        .rows[0][0]
        .as_u64()
        .unwrap_or(0);
    assert!(uses_db >= 1, "expected auth-service -[:USES_DB]-> Database");

    drop(store);
    cleanup_temp_db(&db_path);
}
