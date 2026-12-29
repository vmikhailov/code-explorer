//! Tier-5 workspace locator, conventions, settings, and configuration index tests ported from:
//! - `WorkspaceLocatorTests.cs` (9)
//! - `WorkspaceConventionsTests.cs` (6)
//! - `WorkspaceSettingsTests.cs` (3)
//! - `ConfigurationIndexTests.cs` (5)

#[path = "fixtures/harness.rs"]
mod harness;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use ce_indexing::discovery::discover_workspace;
use ce_indexing::extract::{Layer3ExtractInput, extract_layer3_from_uast};
use ce_indexing::graph::scratch::{AnalysisScratch, CallSliceSignal, ConfigEntry};
use ce_indexing::passes::constants::ConstantsPass;
use ce_indexing::passes::{GraphPass, PassContext};
use ce_indexing::semantics::{DefaultLanguageSemantics, SemanticsRegistry};
use ce_indexing::{
    IndexOptions, IndexerV2, WorkGraph, init_empty_workspace_db, is_default_ignored_dir,
};
use ce_ontology::{
    CallLiteralRole, FileProps, FunctionProps, GraphNode, NodeData, NodeKind, TopicProps,
};
use ce_parser_sdk::{ParserId, ParserRegistry};
use ce_semantics::canonical::{TopicCanonicalParser, TopicDialect};
use ce_storage::{
    CE_DATA_DIR_ENV, CE_DIR, GRAPH_DB_FILE, GraphStore, WorkspacePaths, custom_ce_data_dir_override,
    resolve_ce_data_dir,
};
use ce_uast::{CollectionSyntaxKind, LiteralSyntaxKind, NodePayload, TextSpan, UastArena};

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct EnvVarGuard {
    key: &'static str,
    prev: Option<String>,
}

impl EnvVarGuard {
    fn set(key: &'static str, val: Option<&str>) -> Self {
        let prev = std::env::var(key).ok();
        // SAFETY: serialized via `ENV_LOCK` across all env-mutating tests in this binary.
        unsafe {
            match val {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        Self { key, prev }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        // SAFETY: serialized via `ENV_LOCK`.
        unsafe {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

fn run_constants_pass(graph: &mut WorkGraph, scratch: &mut AnalysisScratch) -> usize {
    let parsers = ParserRegistry::new();
    let semantics = SemanticsRegistry::new();
    let options = IndexOptions::new(".", "test.db");
    let mut ctx = PassContext {
        graph,
        scratch,
        parsers: &parsers,
        semantics: &semantics,
        options: &options,
    };
    ConstantsPass.run(&mut ctx).refs_resolved
}

fn make_json_kv_arena(pairs: &[(&str, &str)]) -> (UastArena, ce_uast::NodeId) {
    let mut arena = UastArena::with_capacity(pairs.len() * 4 + 4);
    let mut kids = Vec::new();
    for &(k, v) in pairs {
        let ks = arena.intern_str(k);
        let vs = arena.intern_str(&format!("\"{v}\""));
        let v_node = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: vs,
            },
        );
        let kv = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: ks,
                value: Some(v_node),
            },
        );
        kids.push(kv);
    }
    let obj_range = arena.push_children(&kids);
    let obj = arena.alloc(
        TextSpan::EMPTY,
        NodePayload::CollectionExpression {
            kind: CollectionSyntaxKind::Object,
            elements: obj_range,
        },
    );
    let doc_range = arena.push_children(&[obj]);
    let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: doc_range });
    (arena, root)
}

// ===========================================================================
// 1. WorkspaceLocatorTests (9 tests)
// ===========================================================================

#[test]
fn locator_initialize_creates_ce_folder_db_and_workspace_paths() {
    let _env_guard = ENV_LOCK.lock().expect("env lock");
    let _ce_var = EnvVarGuard::set(CE_DATA_DIR_ENV, None);

    let ws = harness::TempWorkspace::new("loc_init");
    let paths = WorkspacePaths::new(&ws.root);
    let db_path = paths.default_graph_db();
    init_empty_workspace_db(&db_path, &ws.root, "TestWorkspace").expect("init empty db");

    std::fs::create_dir_all(paths.resolve_queries_dir()).expect("create queries dir");
    std::fs::create_dir_all(paths.resolve_gates_dir()).expect("create gates dir");

    assert_eq!(paths.root(), ws.root.as_path());
    assert!(ws.root.join(CE_DIR).is_dir());
    assert!(paths.resolve_queries_dir().is_dir());
    assert_eq!(db_path, ws.root.join(CE_DIR).join(GRAPH_DB_FILE));
    assert_eq!(paths.resolve_existing_graph_db(), Some(db_path.clone()));

    let store = GraphStore::open_read_only(&db_path).expect("open initialized db");
    let rows = store
        .execute_sql(
            "SELECT id, name FROM nodes WHERE id = 'ws:root'",
            &BTreeMap::new(),
        )
        .expect("query workspace root");
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.rows[0][1], serde_json::json!("TestWorkspace"));
}

#[test]
fn locator_find_when_in_nested_directory_resolves_parent_workspace_artifacts() {
    let _env_guard = ENV_LOCK.lock().expect("env lock");
    let _ce_var = EnvVarGuard::set(CE_DATA_DIR_ENV, None);

    let ws = harness::TempWorkspace::new("loc_nested");
    let paths = WorkspacePaths::new(&ws.root);
    init_empty_workspace_db(&paths.default_graph_db(), &ws.root, "ParentWs").expect("init");

    let nested = ws.root.join("services").join("auth").join("src");
    std::fs::create_dir_all(&nested).expect("create nested");

    // Walk ancestors cleanly just as `ce-cli::workspace_init::find_nearest_workspace` does.
    let mut found: Option<PathBuf> = None;
    let mut cur: Option<&std::path::Path> = Some(nested.as_path());
    while let Some(dir) = cur {
        if WorkspacePaths::new(dir).resolve_existing_graph_db().is_some() {
            found = Some(dir.to_path_buf());
            break;
        }
        cur = dir.parent();
    }

    assert_eq!(found.as_deref(), Some(ws.root.as_path()));
    let found_paths = WorkspacePaths::new(found.expect("parent workspace"));
    assert_eq!(
        found_paths.default_graph_db(),
        ws.root.join(CE_DIR).join(GRAPH_DB_FILE)
    );
}

#[test]
fn locator_when_not_in_workspace_returns_none() {
    let _env_guard = ENV_LOCK.lock().expect("env lock");
    let _ce_var = EnvVarGuard::set(CE_DATA_DIR_ENV, None);

    let ws = harness::TempWorkspace::new("loc_empty");
    let non_ws = ws.root.join("empty");
    std::fs::create_dir_all(&non_ws).expect("create empty");

    let paths = WorkspacePaths::new(&non_ws);
    assert_eq!(paths.resolve_existing_graph_db(), None);
}

#[test]
fn locator_missing_workspace_db_fails_open_read_only_descriptively() {
    let ws = harness::TempWorkspace::new("loc_throw");
    let non_ws = ws.root.join("empty");
    std::fs::create_dir_all(&non_ws).expect("create empty");
    let missing_db = WorkspacePaths::new(&non_ws).default_graph_db();
    assert!(!missing_db.exists());
    let res = GraphStore::open_read_only(&missing_db);
    assert!(res.is_err(), "opening non-existent graph.db must fail");
}

#[test]
fn locator_explicit_workspace_path_resolves_initialized_db() {
    let _env_guard = ENV_LOCK.lock().expect("env lock");
    let _ce_var = EnvVarGuard::set(CE_DATA_DIR_ENV, None);

    let ws = harness::TempWorkspace::new("loc_explicit");
    let paths = WorkspacePaths::new(&ws.root);
    init_empty_workspace_db(&paths.default_graph_db(), &ws.root, "ExplicitWs").expect("init");
    assert_eq!(
        paths.resolve_existing_graph_db(),
        Some(ws.root.join(CE_DIR).join(GRAPH_DB_FILE))
    );
}

#[test]
fn locator_invalid_workspace_path_does_not_resolve_unrelated_db() {
    let _env_guard = ENV_LOCK.lock().expect("env lock");
    let _ce_var = EnvVarGuard::set(CE_DATA_DIR_ENV, None);

    let ws = harness::TempWorkspace::new("loc_invalid");
    let non_ws = ws.root.join("non_existent_or_empty");
    std::fs::create_dir_all(&non_ws).expect("mkdir");
    assert_eq!(WorkspacePaths::new(&non_ws).resolve_existing_graph_db(), None);
}

#[test]
fn locator_ce_data_dir_env_override_relative_and_absolute_works() {
    let _env_guard = ENV_LOCK.lock().expect("env lock");
    let ws = harness::TempWorkspace::new("loc_env");

    // 1. Relative CE_DATA_DIR override
    {
        let _guard = EnvVarGuard::set(CE_DATA_DIR_ENV, Some("custom_ce_state"));
        assert_eq!(
            custom_ce_data_dir_override(),
            Some(PathBuf::from("custom_ce_state"))
        );
        let paths = WorkspacePaths::new(&ws.root);
        assert_eq!(paths.data_dir(), ws.root.join("custom_ce_state"));
        init_empty_workspace_db(&paths.default_graph_db(), &ws.root, "EnvWs").expect("init");
        assert_eq!(
            paths.resolve_existing_graph_db(),
            Some(ws.root.join("custom_ce_state").join(GRAPH_DB_FILE))
        );
    }

    // 2. Absolute CE_DATA_DIR override
    {
        let abs_override = ws.root.join("external_data_dir");
        let abs_str = abs_override.to_string_lossy().into_owned();
        let _guard = EnvVarGuard::set(CE_DATA_DIR_ENV, Some(&abs_str));
        assert_eq!(resolve_ce_data_dir(&ws.root), abs_override);
        let paths = WorkspacePaths::new(&ws.root);
        init_empty_workspace_db(&paths.default_graph_db(), &ws.root, "AbsEnvWs").expect("init");
        assert_eq!(
            paths.resolve_existing_graph_db(),
            Some(abs_override.join(GRAPH_DB_FILE))
        );
    }
}

#[test]
fn locator_from_db_path_resolves_parent_workspace_and_metadata() {
    let _env_guard = ENV_LOCK.lock().expect("env lock");
    let _ce_var = EnvVarGuard::set(CE_DATA_DIR_ENV, None);

    let ws = harness::TempWorkspace::new("loc_dbpath");
    let paths = WorkspacePaths::new(&ws.root);
    let db_path = paths.default_graph_db();
    init_empty_workspace_db(&db_path, &ws.root, "DbPathWs").expect("init");

    let ce_dir = db_path.parent().expect("ce dir");
    let inferred_root = ce_dir.parent().expect("workspace root");
    assert_eq!(inferred_root, ws.root.as_path());
    assert_eq!(
        WorkspacePaths::new(inferred_root).resolve_existing_graph_db(),
        Some(db_path)
    );
}

#[test]
fn locator_global_state_only_dir_without_graph_db_does_not_hijack_subdirectory() {
    let _env_guard = ENV_LOCK.lock().expect("env lock");
    let _ce_var = EnvVarGuard::set(CE_DATA_DIR_ENV, None);

    let ws = harness::TempWorkspace::new("loc_global");
    let fake_home = ws.root.join("fake_home");
    let global_ce = fake_home.join(CE_DIR);
    std::fs::create_dir_all(global_ce.join("bin")).expect("mkdir bin");
    std::fs::write(
        global_ce.join("last_workspace.txt"),
        fake_home.to_string_lossy().as_bytes(),
    )
    .expect("write last_workspace.txt");

    let child_project = fake_home.join("repos").join("app");
    std::fs::create_dir_all(&child_project).expect("mkdir child");

    assert_eq!(
        WorkspacePaths::new(&fake_home).resolve_existing_graph_db(),
        None
    );
    assert_eq!(
        WorkspacePaths::new(&child_project).resolve_existing_graph_db(),
        None
    );
}

// ===========================================================================
// 2. WorkspaceConventionsTests (6 tests)
// ===========================================================================

#[test]
fn conventions_normalize_topic_name_preserves_literal_names() {
    assert_eq!(
        TopicCanonicalParser::parse("REQUEST_RECORDER_EVENTS_OUTPUT", TopicDialect::Plain)
            .topic_name,
        "REQUEST_RECORDER_EVENTS_OUTPUT"
    );
    assert_eq!(
        TopicCanonicalParser::parse("orderStatusChangedTopicName", TopicDialect::Plain).topic_name,
        "orderStatusChangedTopicName"
    );
    assert_eq!(
        TopicCanonicalParser::parse("orders-v1-stream", TopicDialect::Plain).topic_name,
        "orders-v1-stream"
    );
    assert_eq!(
        ce_indexing::ids::topic_id("REQUEST_RECORDER_EVENTS_OUTPUT"),
        "topic:request_recorder_events_output"
    );
    assert_eq!(
        ce_semantics::ids::topic_id("kafka", "orderStatusChangedTopicName"),
        "ws:top:kafka:orderStatusChangedTopicName"
    );
}

#[test]
fn conventions_custom_topic_aliases_resolve_and_preserve_unknown_topics() {
    let mut g = WorkGraph::new();
    let (fidx, _) = g.add_node_or_get(GraphNode::new(
        "file:src/pub.ts",
        "pub.ts",
        NodeData::File(FileProps::default()),
    ));
    let (known_topic, _) = g.add_node_or_get(GraphNode::new(
        "topic:MY_CUSTOM_TOPIC",
        "MY_CUSTOM_TOPIC",
        NodeData::Topic(TopicProps {
            channel: Some("MY_CUSTOM_TOPIC".into()),
            target_kind: ce_ontology::TargetRefKind::SymbolExpr,
            ..Default::default()
        }),
    ));
    g.set_owner(known_topic, Some(fidx), None, 0);

    let (unknown_topic, _) = g.add_node_or_get(GraphNode::new(
        "topic:OTHER_EVENT_TOPIC",
        "OTHER_EVENT_TOPIC",
        NodeData::Topic(TopicProps {
            channel: Some("OTHER_EVENT_TOPIC".into()),
            target_kind: ce_ontology::TargetRefKind::Concrete,
            ..Default::default()
        }),
    ));
    g.set_owner(unknown_topic, Some(fidx), None, 0);

    let mut scratch = AnalysisScratch::default();
    scratch.config_kv.insert(
        fidx,
        vec![
            ConfigEntry {
                key: "topics.MY_CUSTOM_TOPIC".into(),
                value: "orders-feed-v2".into(),
                line: 1,
            },
            ConfigEntry {
                key: "topics.RAW_STREAM".into(),
                value: "raw-events-topic".into(),
                line: 2,
            },
        ],
    );

    run_constants_pass(&mut g, &mut scratch);

    assert_eq!(g.node(known_topic).name, "orders-feed-v2");
    assert_eq!(g.node(unknown_topic).name, "OTHER_EVENT_TOPIC");
}

#[test]
fn conventions_route_prefix_normalization_handles_standard_patterns() {
    assert_eq!(
        ce_indexing::ids::normalize_route("/api/v1", "orders"),
        "/api/v1/orders"
    );
    assert_eq!(
        ce_indexing::ids::normalize_route("/auth/", "/login/"),
        "/auth/login"
    );
    assert_eq!(ce_semantics::normalize_http_route("billing", "invoices"), "/billing/invoices");
    assert_eq!(ce_semantics::normalize_http_route("", "/payments"), "/payments");
    assert_eq!(ce_semantics::normalize_http_route("", ""), "/");
}

#[test]
fn conventions_database_aliases_canonicalize_engines_and_strip_redundant_prefixes() {
    assert_eq!(
        ce_semantics::ids::canonical_db_engine_name("bigquery"),
        Some("BigQuery")
    );
    assert_eq!(
        ce_semantics::ids::canonical_db_engine_name("postgres"),
        Some("PostgreSQL")
    );
    assert_eq!(
        ce_semantics::ids::database_id("BigQuery", "BigQuery.defaults"),
        "ws:db:analytics:bigquery:defaults"
    );
    assert_eq!(
        ce_semantics::ids::database_id("BigQuery", "defaults"),
        "ws:db:analytics:bigquery:defaults"
    );
}

#[test]
fn conventions_domains_json_file_schema_and_path_resolution() {
    let ws = harness::TempWorkspace::new("conv_domains");
    let ce_dir = WorkspacePaths::new(&ws.root).data_dir();
    std::fs::create_dir_all(&ce_dir).expect("mkdir .ce");

    let domains_json = serde_json::json!({
        "domains": {
            "Billing": ["Billing.Service", "PaymentGateway"],
            "OrderManagement": ["Orders.Api", "OrderWorker"]
        }
    });
    let domains_path = ce_dir.join("domains.json");
    std::fs::write(&domains_path, domains_json.to_string()).expect("write domains.json");

    let raw = std::fs::read_to_string(&domains_path).expect("read domains.json");
    let parsed: serde_json::Value = serde_json::from_str(&raw).expect("parse domains.json");
    let billing = parsed["domains"]["Billing"].as_array().expect("billing arr");
    assert!(billing.contains(&serde_json::json!("Billing.Service")));
    assert!(billing.contains(&serde_json::json!("PaymentGateway")));
}

#[test]
fn conventions_combined_topics_and_domains_json_parses_cleanly() {
    let ws = harness::TempWorkspace::new("conv_combined");
    let ce_dir = WorkspacePaths::new(&ws.root).data_dir();
    std::fs::create_dir_all(&ce_dir).expect("mkdir .ce");

    let conventions_json = serde_json::json!({
        "topics": {
            "TEST_TOPIC": "test-v1"
        },
        "domains": {
            "Inventory": ["Inventory.Api", "StockWorker"]
        }
    });
    let path = ce_dir.join("conventions.json");
    std::fs::write(&path, conventions_json.to_string()).expect("write conventions.json");

    let parsed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
    assert_eq!(parsed["topics"]["TEST_TOPIC"], "test-v1");
    assert_eq!(parsed["domains"]["Inventory"][0], "Inventory.Api");
}

// ===========================================================================
// 3. WorkspaceSettingsTests (3 tests)
// ===========================================================================

#[test]
fn settings_default_index_options_and_ignore_dirs_initialized() {
    let ws = harness::TempWorkspace::new("settings_init");
    let opts = IndexOptions::new(&ws.root, ws.db_path("graph.db"));

    assert!(opts.parsing.respect_gitignore);
    assert!(opts.parsing.extra_ignore_dirs.is_empty());
    assert!(is_default_ignored_dir(".git"));
    assert!(is_default_ignored_dir(".ce"));
    assert!(is_default_ignored_dir(".codeexplorer"));
    assert!(is_default_ignored_dir("node_modules"));
    assert!(!is_default_ignored_dir("src"));
}

#[test]
fn settings_exclude_patterns_normalize_and_deduplicate() {
    let p1 = ce_indexing::ids::normalize_rel_path(r"cli\tests\SampleProjects\");
    let p2 = ce_indexing::ids::normalize_rel_path("cli/tests/SampleProjects/");
    let p3 = ce_indexing::ids::normalize_rel_path("./cli/tests/SampleProjects");
    let p4 = ce_indexing::ids::normalize_rel_path("cli/tests/CodeExplorer.Tests/TestData/");

    assert_eq!(p1, "cli/tests/SampleProjects");
    assert_eq!(p1, p2);
    assert_eq!(p2, p3);
    assert_eq!(p4, "cli/tests/CodeExplorer.Tests/TestData");

    let mut opts = IndexOptions::new(".", "graph.db");
    opts.parsing.extra_ignore_dirs.push("SampleProjects".into());
    assert!(opts.is_ignored_dir("sampleprojects"));
    assert!(!opts.is_ignored_dir("UnitTests"));
}

#[test]
fn parsing_options_precedence_cli_over_settings_over_db_over_defaults() {
    use ce_indexing::{KeyIndexMode, ParsingOptions, ScanProfile};
    use ce_ontology::OntologyLayer;
    use ce_storage::IndexedGraphWriter;

    let ws = harness::TempWorkspace::new("parsing_opts_precedence");
    let db_path = ws.root.join(".ce").join("graph.db");
    std::fs::create_dir_all(db_path.parent().unwrap()).expect("mkdir .ce");

    let db_parsing = ParsingOptions {
        profile: ScanProfile::Arch,
        key_index: KeyIndexMode::Extended,
        max_layer: OntologyLayer::L4,
        ..ParsingOptions::default()
    };
    let json_str = db_parsing.to_metadata_json();
    IndexedGraphWriter::write_atomic(
        &db_path,
        &ws.root,
        &[],
        &[],
        &[],
        &[
            (ce_indexing::persist::META_PARSING_OPTIONS_KEY, json_str.as_str()),
            (ce_indexing::persist::META_KEY_INDEX_MODE_KEY, "extended"),
        ],
        false,
    )
    .expect("write seeded db");

    // 1. Without settings.json, for_existing_db inherits from graph.db
    let inherited = IndexOptions::for_existing_db(&ws.root, &db_path);
    assert_eq!(inherited.parsing.profile, ScanProfile::Arch);
    assert_eq!(inherited.parsing.key_index, KeyIndexMode::Extended);
    assert_eq!(inherited.parsing.max_layer, OntologyLayer::L4);

    // 2. settings.json overrides specific fields while preserving others from graph.db
    ws.write(
        ".ce/settings.json",
        r#"{"scan":{"profile":"full","extraIgnoreDirs":["vendor_gen"]}}"#,
    );
    let merged = IndexOptions::for_existing_db(&ws.root, &db_path);
    assert_eq!(merged.parsing.profile, ScanProfile::Full);
    assert_eq!(merged.parsing.key_index, KeyIndexMode::Extended);
    assert_eq!(merged.parsing.max_layer, OntologyLayer::L4);
    assert_eq!(merged.parsing.extra_ignore_dirs, vec!["vendor_gen"]);

    // 3. Explicit CLI override wins over settings.json & DB
    let cli_overridden = merged.with_key_index(KeyIndexMode::Standard);
    assert_eq!(cli_overridden.parsing.key_index, KeyIndexMode::Standard);
}

#[test]
fn settings_discovery_respects_gitignore_exclusion_patterns() {
    let ws = harness::TempWorkspace::new("settings_ignore");
    ws.write(".gitignore", "tests/SampleProjects/\n**/fixtures/**\n");
    ws.write("tests/SampleProjects/App/Program.cs", "class Program {}");
    ws.write("src/fixtures/mock.ts", "export const x = 1;");
    ws.write("fixtures/mock.ts", "export const y = 2;");
    ws.write("tests/UnitTests/ParserTests.cs", "class ParserTests {}");
    ws.write("src/Core/Engine.cs", "class Engine {}");

    // Register a dummy parser for `.cs` and `.ts` via harness extensions or check config/source files.
    let mut reg = ParserRegistry::new();
    let (_, _) = harness::build_registries();
    // Use `.dcs` / `.dts` or `.json` files via `harness::build_registries()` so discovery keeps them.
    let (parsers, _) = harness::build_registries();
    let _ = &mut reg;

    ws.write("tests/SampleProjects/App/Program.dcs", "type Program\nend\n");
    ws.write("src/fixtures/mock.dts", "type Mock\nend\n");
    ws.write("fixtures/mock.dts", "type Mock2\nend\n");
    ws.write("tests/UnitTests/ParserTests.dcs", "type ParserTests\nend\n");
    ws.write("src/Core/Engine.dcs", "type Engine\nend\n");

    let opts = IndexOptions::new(&ws.root, ws.db_path("graph.db"))
        .with_clear(true)
        .with_gitignore(true);
    let disc = discover_workspace(&opts, &parsers, None).expect("discover");
    let paths: Vec<&str> = disc.files.iter().map(|f| f.rel_path.as_str()).collect();

    assert!(!paths.contains(&"tests/SampleProjects/App/Program.dcs"), "paths={paths:?}");
    assert!(!paths.contains(&"src/fixtures/mock.dts"), "paths={paths:?}");
    assert!(!paths.contains(&"fixtures/mock.dts"), "paths={paths:?}");
    assert!(paths.contains(&"tests/UnitTests/ParserTests.dcs"), "paths={paths:?}");
    assert!(paths.contains(&"src/Core/Engine.dcs"), "paths={paths:?}");
}

// ===========================================================================
// 4. ConfigurationIndexTests (5 tests)
// ===========================================================================

#[test]
fn config_index_parses_appsettings_hierarchical_flat_and_screaming_snake_keys() {
    let mut g = WorkGraph::new();
    let (fidx, _) = g.add_node_or_get(GraphNode::new(
        "file:appsettings.json",
        "appsettings.json",
        NodeData::File(FileProps::default()),
    ));
    let (fn_idx, _) = g.add_node_or_get(GraphNode::new(
        "fn:ConsumeConfig",
        "ConsumeConfig",
        NodeData::Function(FunctionProps::default()),
    ));
    g.set_owner(fn_idx, Some(fidx), None, 0);

    // Extract hierarchical config keys from a JSON UAST (`ConnectionStrings.DefaultConnection`, `Kafka.Topics.OrderCreated`, etc.)
    let (mut arena, root) = (UastArena::with_capacity(64), {
        // Build nested JSON UAST matching appsettings.json structure.
        let mut a = UastArena::with_capacity(64);
        let cs_v = a.intern_str("\"Server=127.0.0.1;Database=ShopDb;User Id=sa;Password=secret;\"");
        let cs_lit = a.alloc(
            TextSpan::EMPTY,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: cs_v,
            },
        );
        let cs_k = a.intern_str("DefaultConnection");
        let cs_kv = a.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: cs_k,
                value: Some(cs_lit),
            },
        );
        let cs_r = a.push_children(&[cs_kv]);
        let cs_obj = a.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements: cs_r,
            },
        );
        let cs_top_k = a.intern_str("ConnectionStrings");
        let cs_top = a.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: cs_top_k,
                value: Some(cs_obj),
            },
        );

        let oc_v = a.intern_str("\"shop.orders.v1.created\"");
        let oc_lit = a.alloc(
            TextSpan::EMPTY,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: oc_v,
            },
        );
        let oc_k = a.intern_str("OrderCreated");
        let oc_kv = a.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: oc_k,
                value: Some(oc_lit),
            },
        );
        let topics_r = a.push_children(&[oc_kv]);
        let topics_obj = a.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements: topics_r,
            },
        );
        let topics_k = a.intern_str("Topics");
        let topics_kv = a.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: topics_k,
                value: Some(topics_obj),
            },
        );
        let kafka_r = a.push_children(&[topics_kv]);
        let kafka_obj = a.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements: kafka_r,
            },
        );
        let kafka_k = a.intern_str("Kafka");
        let kafka_top = a.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: kafka_k,
                value: Some(kafka_obj),
            },
        );

        let root_r = a.push_children(&[cs_top, kafka_top]);
        let root_obj = a.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements: root_r,
            },
        );
        let doc_r = a.push_children(&[root_obj]);
        let doc = a.alloc(TextSpan::EMPTY, NodePayload::Document { children: doc_r });
        (a, doc)
    });
    let _ = &mut arena;
    let l3 = extract_layer3_from_uast(
        &root.0,
        root.1,
        &Layer3ExtractInput {
            rel_path: "appsettings.json",
            source: "",
            language: "json",
            project_name: Some("Shop.Host"),
            is_test: false,
            runtime_family: 0,
            policy: ce_parser_sdk::ExtractionPolicy::CONFIG_KV_ONLY,
        },
        &DefaultLanguageSemantics::new(ParserId("json")),
    );

    let mut scratch = AnalysisScratch::default();
    scratch.config_kv.insert(fidx, l3.config_kv);
    for (idx, expr) in [
        "ConnectionStrings:DefaultConnection",
        "DefaultConnection",
        "Kafka:Topics:OrderCreated",
        "OrderCreated",
        "KAFKA_TOPICS_ORDERCREATED",
    ]
    .iter()
    .enumerate()
    {
        scratch.call_slices.push(CallSliceSignal {
            caller: fn_idx,
            callee_name: "GetConfig".into(),
            receiver: None,
            arg_index: idx as u16,
            raw_expr: (*expr).into(),
            resolved_value: None,
            role: CallLiteralRole::Config,
            line: idx as u32 + 1,
        });
    }

    let resolved = run_constants_pass(&mut g, &mut scratch);
    assert_eq!(resolved, 5);
    assert!(
        scratch.call_slices[0]
            .resolved_value
            .as_deref()
            .is_some_and(|v| v.contains("ShopDb"))
    );
    assert!(
        scratch.call_slices[1]
            .resolved_value
            .as_deref()
            .is_some_and(|v| v.contains("ShopDb"))
    );
    assert_eq!(
        scratch.call_slices[2].resolved_value.as_deref(),
        Some("shop.orders.v1.created")
    );
    assert_eq!(
        scratch.call_slices[3].resolved_value.as_deref(),
        Some("shop.orders.v1.created")
    );
    assert_eq!(
        scratch.call_slices[4].resolved_value.as_deref(),
        Some("shop.orders.v1.created")
    );
}

#[test]
fn config_index_parses_dotenv_with_dunder_keys_and_colon_lookup() {
    let mut g = WorkGraph::new();
    let (fidx, _) = g.add_node_or_get(GraphNode::new(
        "file:.env",
        ".env",
        NodeData::File(FileProps::default()),
    ));
    let (fn_idx, _) = g.add_node_or_get(GraphNode::new(
        "fn:LoadEnv",
        "LoadEnv",
        NodeData::Function(FunctionProps::default()),
    ));
    g.set_owner(fn_idx, Some(fidx), None, 0);

    let mut scratch = AnalysisScratch::default();
    scratch.config_kv.insert(
        fidx,
        vec![
            ConfigEntry {
                key: "DATABASE_URL".into(),
                value: "postgres://user:pass@localhost:5432/orders".into(),
                line: 1,
            },
            ConfigEntry {
                key: "REDIS_URL".into(),
                value: "redis://localhost:6379".into(),
                line: 2,
            },
            ConfigEntry {
                key: "KAFKA__TOPICS__ORDER_SUBMITTED".into(),
                value: "orders.submitted.v2".into(),
                line: 3,
            },
            ConfigEntry {
                key: "BILLING_SERVICE_URL".into(),
                value: "http://billing-service:9000".into(),
                line: 4,
            },
        ],
    );
    for (idx, expr) in [
        "DATABASE_URL",
        "Kafka:Topics:OrderSubmitted",
        "OrderSubmitted",
    ]
    .iter()
    .enumerate()
    {
        scratch.call_slices.push(CallSliceSignal {
            caller: fn_idx,
            callee_name: "Get".into(),
            receiver: None,
            arg_index: idx as u16,
            raw_expr: (*expr).into(),
            resolved_value: None,
            role: CallLiteralRole::Config,
            line: idx as u32 + 1,
        });
    }

    let resolved = run_constants_pass(&mut g, &mut scratch);
    assert_eq!(resolved, 3);
    assert!(
        scratch.call_slices[0]
            .resolved_value
            .as_deref()
            .is_some_and(|v| v.contains("postgres://"))
    );
    assert_eq!(
        scratch.call_slices[1].resolved_value.as_deref(),
        Some("orders.submitted.v2")
    );
    assert_eq!(
        scratch.call_slices[2].resolved_value.as_deref(),
        Some("orders.submitted.v2")
    );
}

#[test]
fn config_index_pipeline_preloads_appsettings_configs_and_resolves_targets() {
    let ws = harness::TempWorkspace::new("cfg_pipeline");
    ws.write("PaymentGateway/PaymentGateway.dproj", "name PaymentGateway\n");
    ws.write(
        "PaymentGateway/appsettings.json",
        serde_json::json!({
            "ConnectionStrings": {
                "PaymentDb": "Server=localhost;Database=payments;User Id=sa;Password=secret;"
            },
            "Kafka": {
                "PaymentProcessedTopic": "payments.processed.v1"
            }
        })
        .to_string()
        .as_str(),
    );
    ws.write(
        "PaymentGateway/Worker.dcs",
        "ns PaymentGateway\n\
         type PaymentWorker\n\
           fn Process()\n\
             call bus.PublishAsync(PaymentProcessedTopic)\n\
           end\n\
         end\n",
    );

    let (parsers, semantics) = harness::build_registries();
    let db_path = ws.db_path("graph.db");
    let opts = IndexOptions::new(&ws.root, &db_path)
        .with_clear(true)
        .with_gitignore(false);
    let stats = IndexerV2::new(&parsers, &semantics)
        .scan(&opts)
        .expect("scan");

    assert!(stats.nodes_written > 0);
    let store = GraphStore::open_read_only(&db_path).expect("open db");
    let db_nodes = store
        .execute_sql(
            &format!(
                "SELECT id, name FROM nodes WHERE kind = {}",
                NodeKind::Database.id()
            ),
            &BTreeMap::new(),
        )
        .expect("query db nodes");
    assert!(
        !db_nodes.rows.is_empty(),
        "appsettings.json ConnectionStrings must materialize Database node"
    );
}

#[test]
fn config_index_extracts_json_uast_entries_from_nested_objects() {
    let (arena, root) = make_json_kv_arena(&[
        (
            "DefaultConnection",
            "Server=localhost;Database=VSBS_Retail;Trusted_Connection=True;",
        ),
        ("Default", "Information"),
    ]);
    let l3 = extract_layer3_from_uast(
        &arena,
        root,
        &Layer3ExtractInput {
            rel_path: "appsettings_comments.json",
            source: "// comment\n/* block */\n",
            language: "json",
            project_name: Some("RetailService"),
            is_test: false,
            runtime_family: 0,
            policy: ce_parser_sdk::ExtractionPolicy::CONFIG_KV_ONLY,
        },
        &DefaultLanguageSemantics::new(ParserId("json")),
    );

    assert_eq!(l3.config_kv.len(), 2);
    assert_eq!(l3.config_kv[0].key, "DefaultConnection");
    assert!(l3.config_kv[0].value.contains("VSBS_Retail"));
    assert_eq!(l3.config_kv[1].key, "Default");
    assert_eq!(l3.config_kv[1].value, "Information");
}

#[test]
fn config_index_does_not_extract_numeric_ids_or_sqs_localstack_as_external_service() {
    let sqs_url = "http://sqs.us-east-1.localhost.localstack.cloud:4566/000000000000/requests-queue";
    let partner_url = "https://api.partner.io/000000000000/orders";

    let sqs_uri = ce_semantics::uri::parse_uri(sqs_url).expect("parse sqs uri");
    assert!(
        !sqs_uri.is_remote_rpc_endpoint(),
        "SQS/localstack queue URL must not be treated as a remote external RPC service"
    );

    let partner_uri = ce_semantics::uri::parse_uri(partner_url).expect("parse partner uri");
    assert!(partner_uri.is_remote_rpc_endpoint());
    assert_eq!(partner_uri.host, "api.partner.io");

    // Verify dotnet config UAST extractor skips SQS localstack and emits only api.partner.io
    let (arena, root) = make_json_kv_arena(&[
        ("AWS_QUEUE_URL", sqs_url),
        ("PARTNER_API_URL", partner_url),
    ]);
    let mut pf = ce_semantics::ParsedFile::new("appsettings.json", "json");
    ce_semantics::dotnet::configs::apply_dotnet_config_uast(
        &arena,
        root,
        "",
        "appsettings.json",
        &mut pf,
    );

    let ext_nodes: Vec<&str> = pf
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::ExternalService)
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(ext_nodes, vec!["api.partner.io"]);
}
