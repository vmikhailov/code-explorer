#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use cypher_sql::parser::Parser;
use cypher_sql::{
    compile_with_options, sqlite_dialect, LabelResolver, LabelsExprResolver, RelTypeResolver,
    SchemaConfig, DEFAULT_MAX_PATH_TRAVERSALS,
};
use rusqlite::Connection;

fn node_kind_id(label: &str) -> Option<i32> {
    match label.to_ascii_lowercase().as_str() {
        "service" => Some(1),
        "app" => Some(2),
        "worker" => Some(3),
        "clitool" | "cli_tool" => Some(4),
        "library" => Some(5),
        "sharedlibrary" | "shared_library" => Some(6),
        "database" => Some(7),
        "topic" => Some(8),
        "externalservice" | "external_service" => Some(9),
        "project" => Some(10),
        "endpoint" => Some(11),
        "entrypoint" | "entry_point" => Some(12),
        "table" => Some(13),
        "query" => Some(14),
        "function" => Some(15),
        "type" => Some(16),
        "member" => Some(17),
        "file" => Some(18),
        "folder" => Some(19),
        "package" => Some(20),
        "dataset" | "data_set" => Some(21),
        "cloudservice" | "cloud_service" => Some(22),
        "apiinuse" | "api_in_use" => Some(23),
        "testsuite" | "test_suite" => Some(24),
        "test" => Some(25),
        "procedure" => Some(26),
        "workspace" => Some(27),
        "domain" => Some(28),
        "boundedcontext" | "bounded_context" => Some(29),
        "ingress" => Some(30),
        "scanissue" | "scan_issue" => Some(32),
        "filesstructure" | "files_structure" => Some(33),
        "projectsstructure" | "projects_structure" => Some(34),
        "cloud" => Some(46),
        "dbschema" | "db_schema" => Some(47),
        "module" => Some(48),
        "workload" => Some(49),
        _ => None,
    }
}

fn rel_kind_id(label: &str) -> Option<i32> {
    match label.to_ascii_uppercase().as_str() {
        "CALLS" => Some(1),
        "DEPENDS_ON" => Some(2),
        "SERVICE_CALL" => Some(3),
        "USES_DB" => Some(4),
        "PRODUCES" => Some(5),
        "CONSUMES" => Some(6),
        "CALLS_ENDPOINT" => Some(7),
        "CONTAINS" => Some(8),
        "IMPLEMENTS" => Some(9),
        "WRITES_TO" => Some(10),
        "READS_FROM" => Some(11),
        "EXPOSES" => Some(12),
        "ATTRIBUTED_TO" => Some(13),
        "CONFIGURES" => Some(14),
        "PUBLISHES_TO" => Some(16),
        "SUBSCRIBED_BY" => Some(17),
        "IMPLEMENTED_BY" => Some(18),
        "EXPOSED_BY" => Some(19),
        "HAS_MEMBER" => Some(20),
        "HAS_METHOD" => Some(21),
        "HAS_VARIABLE" => Some(22),
        "HAS_ENTRYPOINT" => Some(23),
        "DECLARES_TYPE" => Some(24),
        "USES_TYPE" => Some(25),
        "OF_TYPE" => Some(26),
        "QUERIED_BY" => Some(27),
        "PERSISTED_IN" => Some(28),
        "TRANSFORMS_TO" => Some(29),
        "LOCATED_IN" => Some(30),
        "USES_CLOUD" => Some(31),
        "USES_GIT" => Some(32),
        "TRIGGERS" => Some(33),
        "TESTS" => Some(34),
        "USES_API" => Some(35),
        "TRANSITIVELY_CALLS" => Some(36),
        "DEFINES" => Some(37),
        "DECLARES" => Some(38),
        "PASSES_LITERAL" => Some(39),
        "INSTANTIATES" => Some(40),
        "INTEGRATES_WITH" => Some(41),
        "DECLARED_IN" => Some(42),
        "QUERIES_DB" => Some(43),
        "SUBSCRIBES_TO" => Some(44),
        "ACCESSED_BY" => Some(45),
        "CALLED_BY" => Some(46),
        "PUBLISHED_BY" => Some(47),
        "BELONGS_TO" => Some(48),
        "DEPLOYS" => Some(49),
        "DEPLOYED_BY" => Some(50),
        "INHERITS_FROM" => Some(55),
        "HOSTED_IN" => Some(70),
        "HANDLES_QUERY" => Some(72),
        "HANDLES_COMMAND" => Some(73),
        "HANDLES_EVENT" => Some(74),
        _ => None,
    }
}

fn v7_schema_config() -> SchemaConfig {
    let mut node_promoted_props = BTreeMap::new();
    node_promoted_props.insert("name".to_owned(), "name".to_owned());
    node_promoted_props.insert("path".to_owned(), "path".to_owned());
    node_promoted_props.insert("file_path".to_owned(), "file_path".to_owned());
    node_promoted_props.insert("nid".to_owned(), "nid".to_owned());

    let label_resolver: LabelResolver = Arc::new(|alias, label| match label.to_ascii_lowercase().as_str() {
        "workload" => Some(format!("{alias}.kind IN (1, 2, 3, 4)")),
        "module" => Some(format!("{alias}.kind IN (1, 2, 3, 4, 5, 6, 24, 25)")),
        _ => node_kind_id(label).map(|id| format!("{alias}.kind = {id}")),
    });

    let rel_type_resolver: RelTypeResolver = Arc::new(|alias, types| {
        if types.is_empty() {
            return None;
        }
        let mut ids = Vec::new();
        for t in types {
            let id = rel_kind_id(t)?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if ids.len() == 1 {
            Some(format!("{alias}.kind = {}", ids[0]))
        } else {
            let list: Vec<String> = ids.iter().map(|i| i.to_string()).collect();
            Some(format!("{alias}.kind IN ({})", list.join(", ")))
        }
    });

    let labels_expr_resolver: LabelsExprResolver = Arc::new(|kind_sql, props_sql| {
        format!(
            "CASE \
             WHEN {kind_sql} IN (1, 2, 3, 4) THEN json_array(ce_node_kind({kind_sql}), 'Workload', 'Module', 'Project') \
             WHEN {kind_sql} IN (5, 6, 24, 25) THEN json_array(ce_node_kind({kind_sql}), 'Module', 'Project') \
             WHEN {kind_sql} = 10 AND json_extract({props_sql}, '$.kind') IS NOT NULL THEN json_array('Project', json_extract({props_sql}, '$.kind')) \
             WHEN {kind_sql} = 10 AND json_extract({props_sql}, '$.role') IS NOT NULL THEN json_array('Project', json_extract({props_sql}, '$.role')) \
             ELSE json_array(ce_node_kind({kind_sql})) END"
        )
    });

    SchemaConfig {
        dialect: sqlite_dialect(),
        nodes_table: Cow::Borrowed("nodes"),
        edges_table: Cow::Borrowed("edges"),
        node_id_col: Cow::Borrowed("nid"),
        node_external_id_col: Some(Cow::Borrowed("id")),
        node_kind_col: Cow::Borrowed("kind"),
        node_kind_decode_fn: Some(Cow::Borrowed("ce_node_kind")),
        node_props_col: Cow::Borrowed("properties"),
        edge_from_col: Cow::Borrowed("from_id"),
        edge_to_col: Cow::Borrowed("to_id"),
        edge_kind_col: Cow::Borrowed("kind"),
        edge_kind_decode_fn: Some(Cow::Borrowed("ce_rel_kind")),
        edge_props_col: Cow::Borrowed("properties"),
        node_promoted_props,
        edge_promoted_props: BTreeMap::new(),
        label_resolver: Some(label_resolver),
        rel_type_resolver: Some(rel_type_resolver),
        labels_expr_resolver: Some(labels_expr_resolver),
        node_prop_resolver: None,
        max_path_traversals: DEFAULT_MAX_PATH_TRAVERSALS,
        allow_unanchored_varlen: true,
        ..SchemaConfig::default()
    }
}

fn resources_queries_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/testdata/ResourcesQueries")
}

#[test]
fn test_all_cypher_files_discovered() {
    let dir = resources_queries_dir();
    assert!(dir.exists(), "Queries dir not found: {}", dir.display());
    let count = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("cypher"))
        .count();
    assert!(count >= 19, "expected >= 19 canonical cypher files, got {}", count);
}

#[test]
fn test_can_parse_and_compile_all_real_queries() {
    let dir = resources_queries_dir();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("cypher"))
        .collect();
    files.sort();
    assert!(files.len() >= 19);

    let cfg = v7_schema_config();
    let mut failures = Vec::new();
    for file in &files {
        let name = file.file_name().unwrap().to_string_lossy();
        let raw = std::fs::read_to_string(file).unwrap();
        let prefix_clause = if name.starts_with("find_refactor_") {
            " WHERE p.id STARTS WITH $wsIdPrefix"
        } else {
            " AND n.id STARTS WITH $wsIdPrefix"
        };
        let prepared = raw
            .replace("{prefixClause}", prefix_clause)
            .replace("{prefixFilter}", "WHERE p.id STARTS WITH $wsIdPrefix")
            .replace("{depth}", "5");

        if let Err(e) = Parser::new(&prepared).parse() {
            failures.push(format!("[{}] PARSE ERROR: {}", name, e));
            continue;
        }
        match compile_with_options(&prepared, BTreeMap::new(), cfg.clone()) {
            Ok(compiled) => {
                if compiled.sql.trim().is_empty() {
                    failures.push(format!("[{}] empty SQL", name));
                }
            }
            Err(e) => {
                failures.push(format!("[{}] COMPILE ERROR: {}", name, e));
            }
        }
    }
    if !failures.is_empty() {
        panic!("{} real queries failed:\n{}", failures.len(), failures.join("\n"));
    }
}

#[test]
fn test_print_architecture_map_sql() {
    let path = resources_queries_dir().join("get_architecture_map_workspace.cypher");
    let raw = std::fs::read_to_string(path).unwrap();
    let compiled = compile_with_options(&raw, BTreeMap::new(), v7_schema_config()).expect("compile");
    assert!(!compiled.sql.is_empty());
}

#[test]
fn test_get_taxonomy_nodes_produces_select_distinct() {
    let path = resources_queries_dir().join("get_taxonomy_nodes.cypher");
    let raw = std::fs::read_to_string(path).unwrap();
    let compiled = compile_with_options(&raw, BTreeMap::new(), v7_schema_config()).expect("compile");
    assert!(
        compiled.sql.starts_with("SELECT DISTINCT"),
        "expected SELECT DISTINCT, got:\n{}",
        compiled.sql
    );
}

#[test]
fn test_benchmark_architecture_map_on_seeded_memory_db() {
    // Seeded in-memory v7 DB (never touches repo .ce/graph.db).
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE nodes (
            nid INTEGER PRIMARY KEY,
            id TEXT NOT NULL UNIQUE,
            kind INTEGER NOT NULL,
            name TEXT,
            path TEXT,
            file_path TEXT,
            properties JSONB NOT NULL
        );
        CREATE TABLE edges (
            from_id INTEGER NOT NULL,
            to_id INTEGER NOT NULL,
            kind INTEGER NOT NULL,
            properties JSONB NOT NULL
        );
        INSERT INTO nodes VALUES (1, 'ws:1', 27, 'Shop', 'c:/work/shop', NULL, '{}');
        INSERT INTO nodes VALUES (2, 'ws:1:ps', 34, 'Projects', NULL, NULL, '{}');
        INSERT INTO nodes VALUES (3, 'ws:1:p1', 10, 'Orders', NULL, NULL, '{"project_type":"rust"}');
        INSERT INTO edges VALUES (1, 2, 8, '{}');
        INSERT INTO edges VALUES (2, 3, 8, '{}');
        "#,
    )
    .unwrap();

    let path = resources_queries_dir().join("get_architecture_map_workspace.cypher");
    let raw = std::fs::read_to_string(path).unwrap();
    let mut params = BTreeMap::new();
    params.insert("workspaceId".to_string(), serde_json::json!("ws:1"));
    let compiled = compile_with_options(&raw, params, v7_schema_config()).expect("compile");

    let start = Instant::now();
    let mut stmt = conn.prepare(&compiled.sql).expect("prepare");
    let mut rows = stmt.query([]).expect("exec");
    let mut count = 0usize;
    while rows.next().unwrap().is_some() {
        count += 1;
    }
    assert!(count >= 1);
    assert!(start.elapsed().as_millis() < 1000);
}

#[test]
fn test_with_labels_aggregation_groups_by_kind() {
    let cypher = r#"
        MATCH (n)
        WITH DISTINCT labels(n)[0] AS kind, count(n) AS count
        RETURN kind, count
        ORDER BY count DESC
    "#;
    let compiled = compile_with_options(cypher, BTreeMap::new(), v7_schema_config()).expect("compile");
    assert!(compiled.sql.contains("GROUP BY"), "{}", compiled.sql);
    assert!(compiled.sql.contains("n.kind"), "{}", compiled.sql);
}
