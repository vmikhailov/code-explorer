//! Verifies that external Rust capability calls (`ApiInUse` + `CALLS`), external `use` -> `Package`
//! imports, and relative / `#include` path resolution work end-to-end and actively trigger
//! `SIG-RS-B-004` and `SIG-RS-C-001` when violated.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexer_v2::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_parser_sdk::ParserRegistry;
use ce_storage::GraphStore;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ce-sig-ext-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create temp dir");
        Self(root)
    }

    fn write(&self, rel: &str, body: &str) {
        let path = self.0.join(rel);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).expect("create parent");
        }
        std::fs::write(&path, body).expect("write file");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn external_rust_api_calls_trigger_sig_b004_and_sig_c001_and_file_depends_on_package() {
    let ws = TempDir::new("rust-sig");
    ws.write(
        "cli/crates/parsers/demo/Cargo.toml",
        r#"[package]
name = "ce-parser-demo"
version = "0.1.0"
edition = "2024"

[dependencies]
tree-sitter = "0.25"
"#,
    );
    ws.write(
        "cli/crates/parsers/demo/src/lib.rs",
        r#"use std::fs::{self, File};
use tree_sitter::Node;

pub fn bad_parser_fn(node: Node<'_>, path: &str) -> String {
    let _f = File::open(path);
    let _k = node.kind();
    fs::read_to_string(path).unwrap_or_default()
}

pub fn clean_parser_fn(node: Node<'_>) -> u16 {
    node.kind_id()
}
"#,
    );

    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&ce_parser_rust::RustPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    let indexer = IndexerV2::new(&parsers, &semantics);

    let db = ws.0.join(".codeexplorer").join("graph.db");
    let opts = IndexOptions::new(&ws.0, &db)
        .with_clear(true)
        .with_gitignore(false);
    indexer.scan(&opts).expect("scan succeeds");

    let store = GraphStore::open_read_only(&db).expect("open store");
    let params = BTreeMap::new();

    // 1. SIG-RS-B-004 query catches both `fs::read_to_string` and `File::open`.
    let b004 = store
        .execute_cypher(
            "MATCH (fn:Function)-[:CALLS]->(target) \
             WHERE fn.file_path STARTS WITH 'cli/crates/parsers/' \
               AND target.name IN ['read_to_string', 'read_dir', 'File::open', 'fs::read_to_string', 'fs::read'] \
             RETURN fn.name AS sym, target.name AS target ORDER BY target.name",
            &params,
        )
        .expect("run b004");
    let b004_targets: Vec<String> = b004
        .rows
        .iter()
        .filter_map(|r| r.get(1).and_then(|v| v.as_str()).map(str::to_owned))
        .collect();
    assert!(
        b004_targets.iter().any(|t| t == "fs::read_to_string"),
        "expected fs::read_to_string in SIG-RS-B-004 hits, got {b004_targets:?}"
    );
    assert!(
        b004_targets.iter().any(|t| t == "File::open"),
        "expected File::open in SIG-RS-B-004 hits, got {b004_targets:?}"
    );

    // 2. SIG-RS-C-001 query catches `node.kind()` in `bad_parser_fn` and NOT `clean_parser_fn`.
    let c001 = store
        .execute_cypher(
            "MATCH (fn:Function)-[:CALLS]->(target) \
             WHERE fn.file_path STARTS WITH 'cli/crates/parsers/' \
               AND target.name IN ['kind', 'first_child_of_kind', 'first_child_of_kinds', 'find_descendant_of_kind'] \
             RETURN fn.name AS sym, target.name AS target",
            &params,
        )
        .expect("run c001");
    let c001_syms: Vec<String> = c001
        .rows
        .iter()
        .filter_map(|r| r.first().and_then(|v| v.as_str()).map(str::to_owned))
        .collect();
    assert_eq!(c001_syms, vec!["bad_parser_fn".to_owned()]);

    // 3. External `use tree_sitter::Node;` resolves `File -[:DEPENDS_ON]-> Package(tree-sitter)`.
    let pkg_deps = store
        .execute_cypher(
            "MATCH (f:File)-[:DEPENDS_ON]->(pkg:Package) \
             WHERE pkg.name = 'tree-sitter' \
             RETURN f.path AS file",
            &params,
        )
        .expect("run file->pkg");
    assert_eq!(
        pkg_deps.rows.len(),
        1,
        "expected File -[:DEPENDS_ON]-> Package(tree-sitter)"
    );
}

#[test]
fn relative_imports_and_cpp_include_suffix_resolve_to_files() {
    let ws = TempDir::new("include-rel");
    ws.write("include/net/socket.h", "int open_socket(void);\n");
    ws.write(
        "src/client.c",
        "#include \"net/socket.h\"\nint main(void) { return open_socket(); }\n",
    );

    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&ce_parser_cpp::CppPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    let indexer = IndexerV2::new(&parsers, &semantics);

    let db = ws.0.join(".codeexplorer").join("graph.db");
    let opts = IndexOptions::new(&ws.0, &db)
        .with_clear(true)
        .with_gitignore(false);
    indexer.scan(&opts).expect("scan succeeds");

    let store = GraphStore::open_read_only(&db).expect("open store");
    let deps = store
        .execute_cypher(
            "MATCH (a:File)-[:DEPENDS_ON]->(b:File) RETURN a.path, b.path",
            &BTreeMap::new(),
        )
        .expect("query file deps");
    assert!(
        deps.rows.iter().any(|r| {
            r.first().and_then(|v| v.as_str()) == Some("src/client.c")
                && r.get(1).and_then(|v| v.as_str()) == Some("include/net/socket.h")
        }),
        "expected src/client.c -[:DEPENDS_ON]-> include/net/socket.h, got {:?}",
        deps.rows
    );
}
