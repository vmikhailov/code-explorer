//! Automated Architectural Invariants (§6 of `docs/architecture/parser-architecture.md`).
//!
//! Enforces compile-time & structural walls across the new 5-layer UAST-only crates:
//! 1. Cargo dependency wall (`parsers/*` have ZERO `ce-ontology`/`ce-semantics`/`ce-indexing`/
//!    `ce-storage` or cross-platform deps; `ce-semantics` has ZERO `tree-sitter`/`arborium-*`/
//!    `parsers/*` deps).
//! 2. Zero `std::fs` inside `parsers/*/src/`.
//! 3. `tree_sitter` usage inside `parsers/*` is confined strictly to frontend converter files
//!    (`src/files/<lang>/{uast,kinds}.rs` or single-file `src/files/<lang>.rs`).
//! 4. Rust 2024 module layout: ZERO `mod.rs` and ZERO `body.rs` inside `ce-parser-sdk`,
//!    `parsers/common`, `parsers/dotnet`, and `ce-semantics`.
//! 5. Every `ParserId` returned by `ProjectParser::preferred_parsers()` resolves in
//!    `ce_parser_sdk::ParserRegistry` after registering `CommonPlatform` + `DotnetPlatform`.

use std::fs;
use std::path::{Path, PathBuf};

use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_sdk::ParserRegistry;

fn crates_root() -> PathBuf {
    // CARGO_MANIFEST_DIR = .../cli/crates/apps/ce-cli
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates dir")
        .to_path_buf()
}

fn collect_rs_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn cargo_dependency_wall_enforced_for_parsers_and_semantics() {
    let root = crates_root();

    // 1. Every parsers/* crate must NEVER depend on ontology, semantics, indexing, storage, or sibling platforms.
    let parser_crates = [
        root.join("parsers").join("common"),
        root.join("parsers").join("dotnet"),
    ];
    let forbidden_parser_deps = [
        "ce-ontology",
        "ce-semantics",
        "ce-indexing",
        "ce-storage",
        "ce-parsers-shared",
        "ce-parsers-oop",
        "ce-parsers-procedural",
        "ce-parsers-functional",
        "ce-parsers-infra",
    ];
    for crate_dir in &parser_crates {
        let toml = fs::read_to_string(crate_dir.join("Cargo.toml")).expect("read Cargo.toml");
        for dep in forbidden_parser_deps {
            assert!(
                !toml.contains(dep),
                "{}: Cargo.toml violates Single-Output Wall by depending on `{dep}`",
                crate_dir.display()
            );
        }
    }

    // 2. ce-semantics must NEVER depend on tree-sitter, arborium-*, or any parsers/* crate.
    let sem_toml = fs::read_to_string(root.join("indexing").join("ce-semantics").join("Cargo.toml"))
        .expect("read indexing/ce-semantics/Cargo.toml");
    for forbidden in [
        "tree-sitter",
        "arborium-",
        "ce-parser-common",
        "ce-parser-dotnet",
        "parsers/",
    ] {
        assert!(
            !sem_toml.contains(forbidden),
            "ce-semantics/Cargo.toml violates Zero-Tree-Sitter Wall by referencing `{forbidden}`"
        );
    }

    // 3. ce-parser-sdk must NEVER depend on ce-ontology or ce-semantics.
    let sdk_toml = fs::read_to_string(root.join("core").join("ce-parser-sdk").join("Cargo.toml"))
        .expect("read core/ce-parser-sdk/Cargo.toml");
    for forbidden in ["ce-ontology", "ce-semantics", "ce-indexing", "ce-storage"] {
        assert!(
            !sdk_toml.contains(forbidden),
            "ce-parser-sdk/Cargo.toml must not depend on `{forbidden}`"
        );
    }
}

#[test]
fn zero_std_fs_in_parsers_crates() {
    let root = crates_root();
    let parser_src_dirs = [
        root.join("parsers").join("common").join("src"),
        root.join("parsers").join("dotnet").join("src"),
    ];
    for src_dir in &parser_src_dirs {
        for file in collect_rs_files(src_dir) {
            let content = fs::read_to_string(&file).expect("read rs");
            let has_std_fs = content
                .lines()
                .map(str::trim)
                .filter(|l| !l.starts_with("//"))
                .any(|l| l.contains("std::fs"));
            assert!(
                !has_std_fs,
                "{}: parsers MUST be pure in-memory transforms (zero `std::fs`)",
                file.display()
            );
        }
    }
}

#[test]
fn tree_sitter_confined_strictly_to_parser_frontend_files() {
    let root = crates_root();

    // Zero tree_sitter anywhere in ce-semantics/src
    for file in collect_rs_files(&root.join("indexing").join("ce-semantics").join("src")) {
        let content = fs::read_to_string(&file).expect("read semantics rs");
        for tok in ["use tree_sitter", "tree_sitter::"] {
            assert!(
                !content.contains(tok),
                "{}: ce-semantics must NEVER touch `{tok}`",
                file.display()
            );
        }
    }

    // In parsers/dotnet/src, tree_sitter is allowed ONLY in src/files/<lang>/{uast,kinds}.rs
    // or single-file src/files/<lang>.rs (never in projects/, lib.rs, files.rs, or razor/xaml).
    let dotnet_src = root.join("parsers").join("dotnet").join("src");
    for file in collect_rs_files(&dotnet_src) {
        let rel = file
            .strip_prefix(&dotnet_src)
            .expect("strip")
            .to_string_lossy()
            .replace('\\', "/");
        let content = fs::read_to_string(&file).expect("read dotnet rs");
        let touches_ts = content.contains("use tree_sitter") || content.contains("tree_sitter::");
        if touches_ts {
            let allowed = (rel.starts_with("files/")
                && (rel.ends_with("/uast.rs") || rel.ends_with("/kinds.rs")))
                || (rel.starts_with("files/") && rel.matches('/').count() == 1);
            assert!(
                allowed,
                "parsers/dotnet/src/{rel}: `tree_sitter` is forbidden outside frontend converter modules"
            );
        }
    }
}

#[test]
fn rust_2024_module_layout_forbids_mod_rs_and_body_rs() {
    let root = crates_root();
    let new_crates = [
        root.join("core").join("ce-parser-sdk").join("src"),
        root.join("parsers").join("common").join("src"),
        root.join("parsers").join("dotnet").join("src"),
        root.join("indexing").join("ce-semantics").join("src"),
        root.join("indexing").join("ce-indexer-v2").join("src"),
    ];
    for src_dir in &new_crates {
        for file in collect_rs_files(src_dir) {
            let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
            assert_ne!(
                name,
                "mod.rs",
                "{}: Rust 2024 crates must use `foo.rs` + `foo/`, NEVER `mod.rs`",
                file.display()
            );
            assert_ne!(
                name,
                "body.rs",
                "{}: forbidden dual converter `body.rs`",
                file.display()
            );
        }
    }
}

#[test]
fn preferred_parsers_integrity_across_registered_platforms() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&DotnetPlatform);

    assert!(
        !reg.all_project_parsers().is_empty(),
        "expected at least one registered ProjectParser"
    );
    for pp in reg.all_project_parsers() {
        for &pid in pp.preferred_parsers() {
            assert!(
                reg.get_file_parser(pid).is_some(),
                "ProjectParser '{}' declares preferred_parser {:?} which is not registered in ParserRegistry",
                pp.id(),
                pid
            );
        }
    }
}
