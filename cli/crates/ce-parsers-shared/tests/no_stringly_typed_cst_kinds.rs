//! Architectural invariant test (`SIG-RS-C-001`):
//! Forbids stringly-typed Tree-sitter CST node kind matching (`.kind()`, `first_child_of_kind(`,
//! `first_child_of_kinds(`, `find_descendant_of_kind(`) in production parser code.
//!
//! All Tree-sitter parsers MUST resolve `u16` `kind_id` tables once per grammar via
//! `ce_parsers_shared::define_node_kinds!` and compare `node.kind_id()`.
//!
//! The sole narrow exception is human-readable diagnostic display (e.g. `ScanIssue` messages),
//! which must be explicitly annotated with `// diagnostic-kind-display`.

use std::fs;
use std::path::{Path, PathBuf};

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs")
            && path.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
        {
            out.push(path);
        }
    }
}

#[test]
fn parsers_must_not_use_stringly_typed_tree_sitter_node_kinds() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let crates_dir = manifest_dir
        .parent()
        .expect("ce-parsers-shared sits inside crates/");

    let parser_src_dirs = [
        crates_dir.join("ce-parsers-shared").join("src"),
        crates_dir.join("ce-parsers-oop").join("src"),
        crates_dir.join("ce-parsers-procedural").join("src"),
        crates_dir.join("ce-parsers-functional").join("src"),
        crates_dir.join("ce-parsers-infra").join("src"),
    ];

    let mut files = Vec::new();
    for dir in &parser_src_dirs {
        collect_rs_files(dir, &mut files);
    }
    assert!(
        !files.is_empty(),
        "expected to scan parser source files under {crates_dir:?}"
    );

    let forbidden = [
        ".kind()",
        "first_child_of_kind(",
        "first_child_of_kinds(",
        "find_descendant_of_kind(",
    ];

    let mut violations = Vec::new();
    for path in files {
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let mut in_test_module = false;
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed == "#[cfg(test)]" {
                in_test_module = true;
            }
            if in_test_module
                || trimmed.starts_with("//")
                || line.contains("diagnostic-kind-display")
            {
                continue;
            }
            for pat in forbidden {
                if line.contains(pat) {
                    let rel = path.strip_prefix(crates_dir).unwrap_or(&path);
                    violations.push(format!(
                        "{}:{} contains forbidden `{pat}`: {}",
                        rel.display(),
                        idx + 1,
                        trimmed
                    ));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "SIG-RS-C-001 violation: stringly-typed Tree-sitter CST kind matching found in parsers (use `define_node_kinds!` + `kind_id()`):\n{}",
        violations.join("\n")
    );
}
