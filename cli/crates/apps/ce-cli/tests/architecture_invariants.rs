//! Automated Architectural Invariants (§6 of `docs/architecture/parser-architecture.md`).
//!
//! Automatically discovers EVERY crate under `cli/crates/parsers/*` and enforces all §6 walls:
//! 1. Cargo dependency wall (`parsers/*` have ZERO `ce-ontology`/`ce-semantics`/`ce-indexing`/
//!    `ce-storage`/legacy `ce-parsers-*` or sibling `parsers/<platform>` deps; `ce-semantics` has
//!    ZERO `tree-sitter`/`arborium-*`/`ts-parser-*`/`parsers/*` deps; `ce-parser-sdk` has ZERO
//!    ontology/semantics/indexing/storage deps).
//! 2. Retired legacy parser crates (`ce-parsers-{shared,oop,procedural,functional,infra}`)
//!    must not exist.
//! 3. Zero `std::fs` inside `parsers/*/src/`.
//! 4. `tree_sitter` usage is ZERO in `ce-semantics/src/` and confined strictly to frontend parser
//!    files inside `parsers/*` (`src/<lang>.rs` or `src/<lang>/{uast,kinds}.rs` in shared crates
//!    `common`/`infra`; `src/files/<lang>/{uast,kinds}.rs` or `src/files/<lang>.rs` in platform crates).
//! 5. Rust 2024 module layout: ZERO `mod.rs` and ZERO `body.rs` inside `ce-parser-sdk`, EVERY
//!    pure-UAST crate under `parsers/*`, `ce-semantics`, and `ce-indexing`.
//! 6. Every `ParserId` returned by `ProjectParser::preferred_parsers()` resolves in
//!    `ce_parser_sdk::ParserRegistry` after registering ALL 26 `PlatformPlugin`s.

use std::fs;
use std::path::{Path, PathBuf};

use ce_parser_abap::AbapPlatform;
use ce_parser_apple::ApplePlatform;
use ce_parser_beam::BeamPlatform;
use ce_parser_cobol::CobolPlatform;
use ce_parser_coldfusion::ColdfusionPlatform;
use ce_parser_common::CommonPlatform;
use ce_parser_cpp::CppPlatform;
use ce_parser_dart::DartPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_enterprise::EnterprisePlatform;
use ce_parser_go::GoPlatform;
use ce_parser_haskell::HaskellPlatform;
use ce_parser_hdl::HdlPlatform;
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
use ce_parser_scientific::ScientificPlatform;
use ce_parser_sdk::ParserRegistry;
use ce_parser_web3::Web3Platform;
use ce_parser_zig::ZigPlatform;

fn crates_root() -> PathBuf {
    // CARGO_MANIFEST_DIR = .../cli/crates/apps/ce-cli
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates dir")
        .to_path_buf()
}

/// Auto-discovers every pure-UAST crate under `cli/crates/parsers/*`.
fn discover_uast_parser_crates(root: &Path) -> Vec<(String, PathBuf)> {
    let parsers_dir = root.join("parsers");
    let mut crates = Vec::new();
    for entry in fs::read_dir(&parsers_dir).expect("read crates/parsers").flatten() {
        let path = entry.path();
        if !path.is_dir() || !path.join("Cargo.toml").is_file() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        crates.push((dir_name, path));
    }
    crates.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        crates.len(),
        26,
        "expected exactly 26 pure-UAST crates under crates/parsers/*, found {}",
        crates.len()
    );
    crates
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
fn retired_legacy_crates_and_uast_bridge_are_deleted() {
    let root = crates_root();
    for legacy in [
        "ce-parsers-shared",
        "ce-parsers-oop",
        "ce-parsers-procedural",
        "ce-parsers-functional",
        "ce-parsers-infra",
    ] {
        let path = root.join("parsers").join(legacy);
        assert!(
            !path.exists(),
            "retired legacy parser crate {} must be deleted",
            path.display()
        );
    }
    let old_v2_dir = root.join("indexing").join("ce-indexer-v2");
    assert!(
        !old_v2_dir.exists(),
        "renamed indexer crate directory {} must not remain",
        old_v2_dir.display()
    );
}

#[test]
fn cargo_dependency_wall_enforced_for_parsers_and_semantics() {
    let root = crates_root();
    let parser_crates = discover_uast_parser_crates(&root);

    let platform_crate_names: Vec<String> = parser_crates
        .iter()
        .filter(|(dir, _)| dir != "common" && dir != "infra")
        .map(|(dir, _)| format!("ce-parser-{dir}"))
        .collect();

    // 1. Every parsers/* crate must NEVER depend on ontology, semantics, indexing, storage,
    //    legacy ce-parsers-*, or any sibling parsers/<platform> crate.
    let forbidden_parser_deps = [
        "ce-ontology",
        "ce-semantics",
        "ce-indexing",
        "ce-indexer-v2",
        "ce-storage",
        "ce-parsers-shared",
        "ce-parsers-oop",
        "ce-parsers-procedural",
        "ce-parsers-functional",
        "ce-parsers-infra",
    ];
    for (dir_name, crate_dir) in &parser_crates {
        let toml = fs::read_to_string(crate_dir.join("Cargo.toml")).expect("read Cargo.toml");
        for dep in forbidden_parser_deps {
            assert!(
                !toml.contains(dep),
                "{}: Cargo.toml violates Single-Output Wall by depending on `{dep}`",
                crate_dir.display()
            );
        }
        let own_pkg_name = format!("ce-parser-{dir_name}");
        for sibling in &platform_crate_names {
            if sibling == &own_pkg_name {
                continue;
            }
            assert!(
                !toml.contains(sibling.as_str()),
                "{}: Cargo.toml violates Zero-Inter-Platform Wall by depending on sibling `{sibling}`",
                crate_dir.display()
            );
        }
    }

    // 2. ce-semantics must NEVER depend on tree-sitter, arborium-*, ts-parser-*, or any parsers/* crate.
    let sem_toml =
        fs::read_to_string(root.join("indexing").join("ce-semantics").join("Cargo.toml"))
            .expect("read indexing/ce-semantics/Cargo.toml");
    for forbidden in [
        "tree-sitter",
        "arborium-",
        "ts-parser-",
        "ce-parser-common",
        "ce-parser-infra",
        "parsers/",
    ] {
        assert!(
            !sem_toml.contains(forbidden),
            "ce-semantics/Cargo.toml violates Zero-Tree-Sitter Wall by referencing `{forbidden}`"
        );
    }
    for sibling in &platform_crate_names {
        assert!(
            !sem_toml.contains(sibling.as_str()),
            "ce-semantics/Cargo.toml must not depend on parser crate `{sibling}`"
        );
    }

    // 3. ce-parser-sdk must NEVER depend on ce-ontology, ce-semantics, ce-indexing, or ce-storage.
    let sdk_toml = fs::read_to_string(root.join("core").join("ce-parser-sdk").join("Cargo.toml"))
        .expect("read core/ce-parser-sdk/Cargo.toml");
    for forbidden in [
        "ce-ontology",
        "ce-semantics",
        "ce-indexing",
        "ce-indexer-v2",
        "ce-storage",
    ] {
        assert!(
            !sdk_toml.contains(forbidden),
            "ce-parser-sdk/Cargo.toml must not depend on `{forbidden}`"
        );
    }
}

#[test]
fn zero_std_fs_in_parsers_crates() {
    let root = crates_root();
    for (_, crate_dir) in discover_uast_parser_crates(&root) {
        let src_dir = crate_dir.join("src");
        for file in collect_rs_files(&src_dir) {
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

    // Across every pure-UAST parsers/* crate, confine tree_sitter strictly to frontend parser files.
    for (dir_name, crate_dir) in discover_uast_parser_crates(&root) {
        let src_dir = crate_dir.join("src");
        let is_shared_flat = dir_name == "common" || dir_name == "infra";
        for file in collect_rs_files(&src_dir) {
            let rel = file
                .strip_prefix(&src_dir)
                .expect("strip")
                .to_string_lossy()
                .replace('\\', "/");
            let content = fs::read_to_string(&file).expect("read parser rs");
            let touches_ts = content
                .lines()
                .map(str::trim)
                .filter(|l| !l.starts_with("//"))
                .any(|l| l.contains("use tree_sitter") || l.contains("tree_sitter::"));
            if touches_ts {
                let allowed = if is_shared_flat {
                    rel != "lib.rs"
                        && (rel.matches('/').count() == 0
                            || rel.ends_with("/uast.rs")
                            || rel.ends_with("/kinds.rs"))
                } else {
                    (rel.starts_with("files/")
                        && (rel.ends_with("/uast.rs") || rel.ends_with("/kinds.rs")))
                        || (rel.starts_with("files/") && rel.matches('/').count() == 1)
                };
                assert!(
                    allowed,
                    "parsers/{dir_name}/src/{rel}: `tree_sitter` is forbidden outside frontend converter modules"
                );
            }
        }
    }
}

#[test]
fn rust_2024_module_layout_forbids_mod_rs_and_body_rs() {
    let root = crates_root();
    let mut src_dirs = vec![
        root.join("core").join("ce-parser-sdk").join("src"),
        root.join("indexing").join("ce-semantics").join("src"),
        root.join("indexing").join("ce-indexing").join("src"),
    ];
    for (_, crate_dir) in discover_uast_parser_crates(&root) {
        src_dirs.push(crate_dir.join("src"));
    }

    for src_dir in &src_dirs {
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
    reg.register_platform(&InfraPlatform);
    reg.register_platform(&DotnetPlatform);
    reg.register_platform(&JvmPlatform);
    reg.register_platform(&JsPlatform);
    reg.register_platform(&PythonPlatform);
    reg.register_platform(&GoPlatform);
    reg.register_platform(&RustPlatform);
    reg.register_platform(&ZigPlatform);
    reg.register_platform(&CppPlatform);
    reg.register_platform(&ApplePlatform);
    reg.register_platform(&BeamPlatform);
    reg.register_platform(&PhpPlatform);
    reg.register_platform(&RubyPlatform);
    reg.register_platform(&DartPlatform);
    reg.register_platform(&LuaPlatform);
    reg.register_platform(&PerlPlatform);
    reg.register_platform(&HaskellPlatform);
    reg.register_platform(&OcamlPlatform);
    reg.register_platform(&AbapPlatform);
    reg.register_platform(&CobolPlatform);
    reg.register_platform(&ColdfusionPlatform);
    reg.register_platform(&ScientificPlatform);
    reg.register_platform(&EnterprisePlatform);
    reg.register_platform(&Web3Platform);
    reg.register_platform(&HdlPlatform);

    assert!(
        reg.all_project_parsers().len() >= 20,
        "expected >= 20 registered ProjectParsers across all platforms, got {}",
        reg.all_project_parsers().len()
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

#[test]
fn zero_stringly_typed_cst_kinds_in_parsers() {
    let root = crates_root();
    let forbidden = [
        ".kind()",
        "first_child_of_kind(",
        "first_child_of_kinds(",
        "find_descendant_of_kind(",
    ];
    let mut violations = Vec::new();
    let mut scanned = 0usize;

    for (dir_name, crate_dir) in discover_uast_parser_crates(&root) {
        let src_dir = crate_dir.join("src");
        for file in collect_rs_files(&src_dir) {
            if file.file_name().and_then(|n| n.to_str()) == Some("tests.rs") {
                continue;
            }
            scanned += 1;
            let content = fs::read_to_string(&file).expect("read parser rs");
            let mut in_cfg_test = false;
            for (idx, line) in content.lines().enumerate() {
                let trimmed = line.trim();
                if trimmed == "#[cfg(test)]" {
                    in_cfg_test = true;
                }
                if in_cfg_test
                    || trimmed.starts_with("//")
                    || line.contains("diagnostic-kind-display")
                {
                    continue;
                }
                for pat in forbidden {
                    if line.contains(pat) {
                        let rel = file
                            .strip_prefix(&src_dir)
                            .expect("strip")
                            .to_string_lossy()
                            .replace('\\', "/");
                        violations.push(format!(
                            "parsers/{dir_name}/src/{rel}:{} uses forbidden `{pat}`: {trimmed}",
                            idx + 1
                        ));
                    }
                }
            }
        }
    }

    assert!(scanned > 0, "expected to scan parser source files");
    assert!(
        violations.is_empty(),
        "SIG-RS-C-001 violation(s) — use `define_node_kinds!` + `kind_id()` instead of stringly-typed `.kind()`:\n{}",
        violations.join("\n")
    );
}
