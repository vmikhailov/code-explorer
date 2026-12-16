#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cypher_sql::parser::Parser;
use cypher_sql::{
    compile_with_options, sqlite_dialect, LabelResolver, LabelsExprResolver, RelTypeResolver,
    SchemaConfig, Value, DEFAULT_MAX_PATH_TRAVERSALS,
};
use rusqlite::functions::FunctionFlags;
use rusqlite::types::ValueRef;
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

fn decode_node_kind(id: i64) -> String {
    match id {
        1 => "Service",
        2 => "App",
        3 => "Worker",
        4 => "CliTool",
        5 => "Library",
        6 => "SharedLibrary",
        7 => "Database",
        8 => "Topic",
        9 => "ExternalService",
        10 => "Project",
        11 => "Endpoint",
        12 => "EntryPoint",
        13 => "Table",
        14 => "Query",
        15 => "Function",
        16 => "Type",
        17 => "Member",
        18 => "File",
        19 => "Folder",
        20 => "Package",
        21 => "DataSet",
        22 => "CloudService",
        23 => "ApiInUse",
        24 => "TestSuite",
        25 => "Test",
        26 => "Procedure",
        27 => "Workspace",
        28 => "Domain",
        29 => "BoundedContext",
        30 => "Ingress",
        32 => "ScanIssue",
        33 => "FilesStructure",
        34 => "ProjectsStructure",
        46 => "Cloud",
        47 => "DbSchema",
        48 => "Module",
        49 => "Workload",
        _ => return id.to_string(),
    }
    .to_string()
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
        "HOSTED_IN" => Some(70),
        "INHERITS_FROM" => Some(55),
        _ => None,
    }
}

fn decode_rel_kind(id: i64) -> String {
    match id {
        1 => "CALLS",
        2 => "DEPENDS_ON",
        3 => "SERVICE_CALL",
        4 => "USES_DB",
        5 => "PRODUCES",
        6 => "CONSUMES",
        7 => "CALLS_ENDPOINT",
        8 => "CONTAINS",
        9 => "IMPLEMENTS",
        10 => "WRITES_TO",
        11 => "READS_FROM",
        12 => "EXPOSES",
        13 => "ATTRIBUTED_TO",
        14 => "CONFIGURES",
        16 => "PUBLISHES_TO",
        17 => "SUBSCRIBED_BY",
        18 => "IMPLEMENTED_BY",
        19 => "EXPOSED_BY",
        20 => "HAS_MEMBER",
        21 => "HAS_METHOD",
        22 => "HAS_VARIABLE",
        23 => "HAS_ENTRYPOINT",
        24 => "DECLARES_TYPE",
        25 => "USES_TYPE",
        26 => "OF_TYPE",
        27 => "QUERIED_BY",
        28 => "PERSISTED_IN",
        29 => "TRANSFORMS_TO",
        30 => "LOCATED_IN",
        31 => "USES_CLOUD",
        32 => "USES_GIT",
        33 => "TRIGGERS",
        34 => "TESTS",
        35 => "USES_API",
        36 => "TRANSITIVELY_CALLS",
        37 => "DEFINES",
        38 => "DECLARES",
        39 => "PASSES_LITERAL",
        40 => "INSTANTIATES",
        41 => "INTEGRATES_WITH",
        42 => "DECLARED_IN",
        43 => "QUERIES_DB",
        44 => "SUBSCRIBES_TO",
        45 => "ACCESSED_BY",
        46 => "CALLED_BY",
        47 => "PUBLISHED_BY",
        48 => "BELONGS_TO",
        49 => "DEPLOYS",
        50 => "DEPLOYED_BY",
        55 => "INHERITS_FROM",
        70 => "HOSTED_IN",
        _ => return id.to_string(),
    }
    .to_string()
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

fn register_sqlite_cypher_functions(conn: &Connection) {
    let det = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;

    conn.create_scalar_function("ce_node_kind", 1, det, |ctx| {
        let out: Option<String> = match ctx.get_raw(0) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(decode_node_kind(i)),
            ValueRef::Real(f) => Some(decode_node_kind(f as i64)),
            ValueRef::Text(b) => {
                let s = String::from_utf8_lossy(b);
                if let Ok(n) = s.parse::<i64>() {
                    Some(decode_node_kind(n))
                } else {
                    Some(s.into_owned())
                }
            }
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })
    .unwrap();

    conn.create_scalar_function("ce_rel_kind", 1, det, |ctx| {
        let out: Option<String> = match ctx.get_raw(0) {
            ValueRef::Null => None,
            ValueRef::Integer(i) => Some(decode_rel_kind(i)),
            ValueRef::Real(f) => Some(decode_rel_kind(f as i64)),
            ValueRef::Text(b) => {
                let s = String::from_utf8_lossy(b);
                if let Ok(n) = s.parse::<i64>() {
                    Some(decode_rel_kind(n))
                } else {
                    Some(s.into_owned())
                }
            }
            ValueRef::Blob(_) => None,
        };
        Ok(out)
    })
    .unwrap();

    conn.create_scalar_function("power", 2, det, |ctx| {
        let x: f64 = ctx.get(0)?;
        let y: f64 = ctx.get(1)?;
        Ok(x.powf(y))
    })
    .unwrap();

    conn.create_scalar_function("sqrt", 1, det, |ctx| {
        let x: f64 = ctx.get(0)?;
        Ok(x.sqrt())
    })
    .unwrap();

    conn.create_scalar_function("regexp", 2, det, |ctx| {
        let pattern: Option<String> = ctx.get(0)?;
        let input: Option<String> = ctx.get(1)?;
        let (Some(pat), Some(inp)) = (pattern, input) else {
            return Ok(0i64);
        };
        if pat.is_empty() || inp.is_empty() {
            return Ok(0i64);
        }
        // Simple case-insensitive prefix / wildcard matching for tests without regex crate
        let (ci, body) = if let Some(rest) = pat.strip_prefix("(?i)") {
            (true, rest)
        } else {
            (false, pat.as_str())
        };
        let hay = if ci {
            Cow::Owned(inp.to_ascii_lowercase())
        } else {
            Cow::Borrowed(inp.as_str())
        };
        let needle_raw = body.trim_matches('^').trim_matches('$').replace(".*", "");
        let needle = if ci {
            needle_raw.to_ascii_lowercase()
        } else {
            needle_raw
        };
        let matched = if body.starts_with('^') && !body.starts_with("^.*") {
            hay.starts_with(&needle)
        } else {
            hay.contains(&needle)
        };
        Ok(if matched { 1i64 } else { 0i64 })
    })
    .unwrap();

    conn.create_scalar_function("reverse", 1, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        Ok(s.map(|t| t.chars().rev().collect::<String>()))
    })
    .unwrap();

    conn.create_scalar_function("split", 2, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        let delim: Option<String> = ctx.get(1)?;
        let Some(s) = s else {
            return Ok("[]".to_string());
        };
        let d = delim.as_deref().unwrap_or(",");
        let parts: Vec<&str> = s.split(d).collect();
        Ok(serde_json::to_string(&parts).unwrap_or_else(|_| "[]".to_string()))
    })
    .unwrap();

    conn.create_scalar_function("properties", 1, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        Ok(s.unwrap_or_else(|| "{}".to_string()))
    })
    .unwrap();

    conn.create_scalar_function("keys", 1, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        let Some(s) = s else {
            return Ok("[]".to_string());
        };
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&s) {
            let keys: Vec<&str> = map.keys().map(String::as_str).collect();
            return Ok(serde_json::to_string(&keys).unwrap_or_else(|_| "[]".to_string()));
        }
        Ok("[]".to_string())
    })
    .unwrap();

    conn.create_scalar_function("head", 1, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        let res = s
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| match v {
                Value::Array(arr) => arr.into_iter().next(),
                _ => None,
            })
            .and_then(|v| match v {
                Value::Null => None,
                Value::String(s) => Some(s),
                other => Some(other.to_string()),
            });
        Ok(res)
    })
    .unwrap();

    conn.create_scalar_function("last", 1, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        let res = s
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| match v {
                Value::Array(arr) => arr.into_iter().last(),
                _ => None,
            })
            .and_then(|v| match v {
                Value::Null => None,
                Value::String(s) => Some(s),
                other => Some(other.to_string()),
            });
        Ok(res)
    })
    .unwrap();

    conn.create_scalar_function("tail", 1, det, |ctx| {
        let s: Option<String> = ctx.get(0)?;
        let res = s
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| match v {
                Value::Array(arr) if arr.len() > 1 => serde_json::to_string(&arr[1..]).ok(),
                _ => None,
            })
            .unwrap_or_else(|| "[]".to_string());
        Ok(res)
    })
    .unwrap();

    conn.create_scalar_function("range", 3, det, |ctx| {
        let start: i64 = ctx.get(0)?;
        let end: i64 = ctx.get(1)?;
        let mut step: i64 = ctx.get(2)?;
        if step == 0 {
            step = 1;
        }
        let mut list = Vec::new();
        let mut cur = start;
        if step > 0 {
            while cur <= end && list.len() < 10_000 {
                list.push(cur);
                cur = match cur.checked_add(step) {
                    Some(n) => n,
                    None => break,
                };
            }
        } else {
            while cur >= end && list.len() < 10_000 {
                list.push(cur);
                cur = match cur.checked_add(step) {
                    Some(n) => n,
                    None => break,
                };
            }
        }
        Ok(serde_json::to_string(&list).unwrap_or_else(|_| "[]".to_string()))
    })
    .unwrap();
}

fn setup_v7_memory_db() -> Connection {
    let conn = Connection::open_in_memory().expect("open memory sqlite");
    register_sqlite_cypher_functions(&conn);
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
        CREATE INDEX idx_edges_from ON edges(from_id);
        CREATE INDEX idx_edges_to ON edges(to_id);
        CREATE INDEX idx_edges_kind ON edges(kind);
        CREATE INDEX idx_nodes_kind ON nodes(kind);
        "#,
    )
    .expect("create v7 schema");
    conn
}

fn collect_cypher_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read dir {}: {}", dir.display(), e))
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let p = entry.path();
        if p.is_dir() {
            collect_cypher_files(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("cypher") {
            out.push(p);
        }
    }
}

fn extract_at_params(sql: &str) -> Vec<String> {
    let mut params = Vec::new();
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'@' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if i > start + 1 {
                let pname = sql[start..i].to_string();
                if !params.contains(&pname) {
                    params.push(pname);
                }
            }
            continue;
        }
        i += 1;
    }
    params
}

fn testdata_queries_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/testdata/Queries")
}

#[test]
fn file_based_cypher_test_data_all_queries_parse_compile_explain_and_execute() {
    let queries_dir = testdata_queries_dir();
    assert!(
        queries_dir.exists(),
        "TestData/Queries not found at {}",
        queries_dir.display()
    );

    let mut files = Vec::new();
    collect_cypher_files(&queries_dir, &mut files);
    assert!(
        files.len() >= 133,
        "expected >= 133 .cypher files, found {}",
        files.len()
    );

    let conn = setup_v7_memory_db();
    let cfg = v7_schema_config();
    let mut failures = Vec::new();

    for file in &files {
        let rel = file
            .strip_prefix(&queries_dir)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/");
        let query_text = std::fs::read_to_string(file).unwrap();

        let ast = match Parser::new(&query_text).parse() {
            Ok(a) => a,
            Err(e) => {
                failures.push(format!("[{}] PARSE ERROR: {}", rel, e));
                continue;
            }
        };
        if ast.matches.is_empty() {
            failures.push(format!("[{}] expected non-empty matches", rel));
            continue;
        }
        if ast.return_clause.items.is_empty() {
            failures.push(format!("[{}] expected non-empty return clause", rel));
            continue;
        }

        let compiled = match compile_with_options(&query_text, BTreeMap::new(), cfg.clone()) {
            Ok(c) => c,
            Err(e) => {
                failures.push(format!("[{}] COMPILE ERROR: {}", rel, e));
                continue;
            }
        };
        if compiled.sql.trim().is_empty() {
            failures.push(format!("[{}] compiled SQL is empty", rel));
            continue;
        }

        let param_names = extract_at_params(&compiled.sql);
        let dummy_int = rusqlite::types::Value::Integer(10);
        let dummy_str = rusqlite::types::Value::Text("dummy_val".to_string());
        let bound: Vec<(&str, &dyn rusqlite::ToSql)> = param_names
            .iter()
            .map(|p| {
                let low = p.to_ascii_lowercase();
                let v: &dyn rusqlite::ToSql = if low.contains("skip") || low.contains("limit") {
                    &dummy_int
                } else {
                    &dummy_str
                };
                (p.as_str(), v)
            })
            .collect();

        // 1. EXPLAIN QUERY PLAN
        let explain_sql = format!("EXPLAIN QUERY PLAN {}", compiled.sql);
        let mut explain_stmt = match conn.prepare(&explain_sql) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!(
                    "[{}] EXPLAIN PREPARE ERROR: {}\nSQL:\n{}",
                    rel, e, compiled.sql
                ));
                continue;
            }
        };
        if let Err(e) = explain_stmt.query(bound.as_slice()).and_then(|mut r| {
            while r.next()?.is_some() {}
            Ok(())
        }) {
            failures.push(format!(
                "[{}] EXPLAIN EXEC ERROR: {}\nSQL:\n{}",
                rel, e, compiled.sql
            ));
            continue;
        }

        // 2. Direct execution
        let mut exec_stmt = match conn.prepare(&compiled.sql) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!(
                    "[{}] EXEC PREPARE ERROR: {}\nSQL:\n{}",
                    rel, e, compiled.sql
                ));
                continue;
            }
        };
        if let Err(e) = exec_stmt.query(bound.as_slice()).and_then(|mut r| {
            while r.next()?.is_some() {}
            Ok(())
        }) {
            failures.push(format!(
                "[{}] EXEC RUN ERROR: {}\nSQL:\n{}",
                rel, e, compiled.sql
            ));
            continue;
        }
    }

    if !failures.is_empty() {
        panic!(
            "{} / {} file-based Cypher queries failed:\n\n{}",
            failures.len(),
            files.len(),
            failures.join("\n\n")
        );
    }
}
