//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-rust` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_rust::RustPlatform;
use ce_parser_rust::files::rust;
use ce_parser_rust::projects::cargo;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::enricher::analyze_function_body_scopes;
use ce_uast::{
    ControlFlowKind, DependencyScope, NodePayload, ProjectRefKind, ProjectRoleHint,
    PropertySheetKind,
};

#[test]
fn rust_emits_typed_uast_nodes() {
    let src = r#"
use axum::Router;
use sqlx::PgPool;

pub trait Repository: Send + Sync {
    fn count(&self) -> usize;
}

#[derive(Debug, Clone)]
#[sea_orm(table_name = "orders")]
pub struct OrderRepo {
    pub pool: PgPool,
}

impl Repository for OrderRepo {
    fn count(&self) -> usize {
        if self.pool.is_closed() {
            // intentionally empty
        }
        let _ = sqlx::query!("SELECT id FROM orders");
        0
    }
}

#[get("/orders")]
pub async fn list_orders(limit: usize) -> usize {
    limit
}
"#;
    let ctx = ParseContext::new("src/orders.rs", src);
    let (arena, root) = rust::RustParser.parse_to_uast(&ctx).expect("parse Rust");
    assert_eq!(arena.all_imports.len(), 2);
    assert_eq!(arena.all_types.len(), 2);
    assert!(arena.all_functions.len() >= 3);
    assert!(!arena.all_calls.is_empty());

    let mut has_impl = false;
    let mut has_derived_debug = false;
    let mut has_sea_orm_attr = false;
    let mut has_get_attr = false;
    let mut has_commented_block = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ImplDeclaration {
                    target_type,
                    trait_type,
                    ..
                } => {
                    assert_eq!(target_type.as_trimmed(src), "OrderRepo");
                    assert_eq!(trait_type.as_trimmed(src), "Repository");
                    has_impl = true;
                }
                NodePayload::Annotation { name, .. } => match name.as_trimmed(src) {
                    "Debug" => has_derived_debug = true,
                    "sea_orm" => has_sea_orm_attr = true,
                    "get" => has_get_attr = true,
                    _ => {}
                },
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    has_commented_block = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_impl, "impl block must emit ImplDeclaration");
    assert!(has_derived_debug, "#[derive(Debug)] must emit Annotation");
    assert!(has_sea_orm_attr, "#[sea_orm(...)] must emit Annotation");
    assert!(has_get_attr, "#[get(...)] must emit Annotation");
    assert!(has_commented_block, "BlockStatement.has_comment must be preserved");
}

#[test]
fn cargo_workspace_and_package_emit_uast() {
    let ws_src = r#"
[workspace]
resolver = "2"
members = ["crates/*"]
exclude = ["crates/legacy"]

[workspace.package]
version = "2.0.0"
edition = "2024"

[workspace.dependencies]
serde = "1.0"
axum = "0.8"
"#;
    let (wa, wroot) = cargo::CargoTomlParser
        .parse_manifest_to_uast(&ParseContext::new("Cargo.toml", ws_src))
        .expect("workspace Cargo.toml");
    let mut found_ws = false;
    let mut found_sheet = false;
    let mut found_glob = false;
    wa.walk_preorder_pruning(wroot, |id| {
        if let Some(n) = wa.get(id) {
            match &n.payload {
                NodePayload::WorkspaceDeclaration { ecosystem, .. } => {
                    assert_eq!(wa.slice_trimmed(*ecosystem, ws_src), "rust");
                    found_ws = true;
                }
                NodePayload::PropertySheetDeclaration { kind, .. } => {
                    assert_eq!(*kind, PropertySheetKind::PackageVersions);
                    found_sheet = true;
                }
                NodePayload::ProjectReference {
                    target_path, kind, ..
                } if *kind == ProjectRefKind::WorkspaceGlob => {
                    assert_eq!(wa.slice_trimmed(*target_path, ws_src), "crates/*");
                    found_glob = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_ws && found_sheet && found_glob);

    let pkg_src = r#"
[package]
name = "orders-api"
version.workspace = true
edition = "2024"

[dependencies]
axum.workspace = true
shared = { path = "../shared" }
tokio = { version = "1.40", features = ["full"] }

[dev-dependencies]
rstest = "0.23"
"#;
    let (pa, proot) = cargo::CargoTomlParser
        .parse_manifest_to_uast(&ParseContext::new("crates/orders-api/Cargo.toml", pkg_src))
        .expect("package Cargo.toml");
    let mut found_proj = false;
    let mut found_ws_dep = false;
    let mut found_dev_dep = false;
    let mut found_path_ref = false;
    pa.walk_preorder_pruning(proot, |id| {
        if let Some(n) = pa.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(pa.slice_trimmed(*name, pkg_src), "orders-api");
                    assert_eq!(*role_hint, ProjectRoleHint::Unknown);
                    found_proj = true;
                }
                NodePayload::PackageDependency {
                    name,
                    scope,
                    is_workspace_inherited,
                    ..
                } => match pa.slice_trimmed(*name, pkg_src) {
                    "axum" => {
                        assert!(*is_workspace_inherited);
                        assert_eq!(*scope, DependencyScope::Runtime);
                        found_ws_dep = true;
                    }
                    "rstest" => {
                        assert_eq!(*scope, DependencyScope::Dev);
                        found_dev_dep = true;
                    }
                    _ => {}
                },
                NodePayload::ProjectReference {
                    target_path, kind, ..
                } => {
                    assert_eq!(pa.slice_trimmed(*target_path, pkg_src), "../shared");
                    assert_eq!(*kind, ProjectRefKind::ProjectRef);
                    found_path_ref = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_ws_dep && found_dev_dep && found_path_ref);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&RustPlatform);
    for pp in reg.all_project_parsers() {
        for &pid in pp.preferred_parsers() {
            assert!(
                reg.get_file_parser(pid).is_some(),
                "ProjectParser '{}' references unregistered preferred ParserId '{}'",
                pp.id(),
                pid
            );
        }
    }
}

#[test]
fn rust_let_else_and_mut_closure_params() {
    let src = "fn demo(opt: Option<i32>) -> i32 {\n    let Some(v) = opt else { return fallback(); };\n    let add = |mut x, mut\ty| { x += y; x };\n    add(v, 1)\n}\n";
    let ctx = ParseContext::new("src/demo.rs", src);
    let (arena, root) = rust::RustParser
        .parse_to_uast(&ctx)
        .expect("parse Rust");

    let mut has_fallback_call = false;
    let mut mut_params = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::CallExpression { method, .. }
                    if arena.slice_trimmed(*method, src) == "fallback" =>
                {
                    has_fallback_call = true;
                }
                NodePayload::ParameterDeclaration {
                    name, modifiers, ..
                } if modifiers.contains(ce_uast::SyntaxModifiers::MUTABLE) => {
                    mut_params.push(arena.slice_trimmed(*name, src).to_owned());
                }
                _ => {}
            }
        }
        true
    });

    assert!(has_fallback_call, "let-else alternative call must be preserved");
    assert_eq!(mut_params, vec!["x".to_owned(), "y".to_owned()]);
}

#[test]
fn rust_match_arms_and_matches_macro_count_string_patterns_end_to_end() {
    let src = r####"
fn classify_str(s: &str, cond: bool) -> i32 {
    match s {
        "alpha" => 1,
        r#"raw"# => 2,
        "beta" if cond => 3,
        "gamma" | "delta" => 4,
        _ => 0,
    }
}

fn check_matches_macro(s: &str, opt: Option<&str>) -> bool {
    let a = matches!(s, "a" | "b" | "c" | "d" | "e" | "f");
    let b = std::matches!(opt, Some(r#"raw_inner"#) | Some("str_inner"));
    a && b
}

fn classify_num(n: u32) -> i32 {
    match n {
        42 => 1,
        99 => 2,
        _ => 0,
    }
}
"####;
    let ctx = ParseContext::new("src/dispatch.rs", src);
    let (arena, _root) = rust::RustParser.parse_to_uast(&ctx).expect("parse Rust");

    let find_fn_metrics = |fn_name: &str| {
        let fn_id = arena
            .all_functions
            .iter()
            .copied()
            .find(|&id| {
                matches!(
                    arena.get(id).map(|n| &n.payload),
                    Some(NodePayload::FunctionDeclaration { name, .. })
                        if arena.slice_trimmed(*name, src) == fn_name
                )
            })
            .expect("function present");
        let Some(NodePayload::FunctionDeclaration { body: Some(body_id), .. }) =
            arena.get(fn_id).map(|n| &n.payload)
        else {
            panic!("missing body for {fn_name}");
        };
        analyze_function_body_scopes(&arena, *body_id, src).metrics
    };

    // Verify match_arm emits ControlFlowKind::Branch nodes.
    let branch_count = arena
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.payload,
                NodePayload::ControlFlowStatement {
                    kind: ControlFlowKind::Branch,
                    ..
                }
            )
        })
        .count();
    assert!(branch_count >= 8, "expected Branch nodes for match arms, got {branch_count}");

    let m_classify = find_fn_metrics("classify_str");
    assert_eq!(m_classify.string_match_arms, 5);
    assert!(m_classify.cyclomatic_complexity >= 5);

    let m_matches = find_fn_metrics("check_matches_macro");
    assert_eq!(m_matches.string_match_arms, 8);
    assert!(m_matches.cyclomatic_complexity >= 4);
    assert!(m_matches.cognitive_complexity >= 2);

    let m_num = find_fn_metrics("classify_num");
    assert_eq!(m_num.string_match_arms, 0);
    assert_eq!(
        m_num.magic_number_count, 0,
        "direct numeric match patterns (42, 99) must not inflate magic_number_count"
    );
}

#[test]
fn rust_match_arms_edge_cases_nested_raw_guards_and_numeric_patterns() {
    let src = r####"
struct Pair<'a> { left: &'a str, right: &'a str }

fn nested_patterns(t: (&str, &str), p: Pair<'_>, sl: &[&str]) -> i32 {
    let a = match t { ("k1", "k2") => 1, _ => 0 };
    let b = match p { Pair { left: "k3", right: "k4" } => 1, _ => 0 };
    let c = match sl { ["k5", "k6", ..] => 1, _ => 0 };
    a + b + c
}

fn raw_hashes(s: &str) -> i32 {
    match s {
        r##"raw2"## => 1,
        r###"raw3"### => 2,
        _ => 0,
    }
}

fn qualified_matches(s: &str, cond: bool) -> bool {
    let a = core::matches!(s, "a" | "b");
    let b = std::matches!(s, "c" | "d");
    let c = ::core::matches!(s, "e" | "f");
    let d = matches!(s, "g" | "h" if cond);
    a && b && c && d
}

fn guard_with_string_lit(s: &str, other: &str) -> i32 {
    match s {
        "pat1" if other.contains("guard_not_pattern") => 1,
        _ => 0,
    }
}

fn matches_guard_and_scrutinee_lits(s: &str, other: &str) -> bool {
    let a = matches!(s, "pat1" if other.contains("guard_not_pattern"));
    let b = matches!(s.trim_start_matches("scrutinee_not_pattern"), "pat2");
    a && b
}

fn numeric_nested_arms(n: i32) -> i32 {
    match n {
        42 | 99 => 1,
        -77 => 2,
        _ => 0,
    }
}
"####;
    let ctx = ParseContext::new("src/edge_dispatch.rs", src);
    let (arena, _root) = rust::RustParser.parse_to_uast(&ctx).expect("parse Rust");

    let find_fn_metrics = |fn_name: &str| {
        let fn_id = arena
            .all_functions
            .iter()
            .copied()
            .find(|&id| {
                matches!(
                    arena.get(id).map(|n| &n.payload),
                    Some(NodePayload::FunctionDeclaration { name, .. })
                        if arena.slice_trimmed(*name, src) == fn_name
                )
            })
            .expect("function present");
        let Some(NodePayload::FunctionDeclaration { body: Some(body_id), .. }) =
            arena.get(fn_id).map(|n| &n.payload)
        else {
            panic!("missing body for {fn_name}");
        };
        analyze_function_body_scopes(&arena, *body_id, src).metrics
    };

    assert_eq!(find_fn_metrics("nested_patterns").string_match_arms, 6);
    assert_eq!(find_fn_metrics("raw_hashes").string_match_arms, 2);
    assert_eq!(find_fn_metrics("qualified_matches").string_match_arms, 8);
    assert_eq!(
        find_fn_metrics("guard_with_string_lit").string_match_arms, 1,
        "string literals in match arm `if` guards must not inflate string_match_arms"
    );
    assert_eq!(
        find_fn_metrics("matches_guard_and_scrutinee_lits").string_match_arms, 2,
        "string literals in matches!() scrutinee or `if` guard must not inflate string_match_arms"
    );
    let m_num = find_fn_metrics("numeric_nested_arms");
    assert_eq!(m_num.string_match_arms, 0);
    assert_eq!(
        m_num.magic_number_count, 0,
        "numeric or/negative match arm patterns (42 | 99, -77) must not inflate magic_number_count"
    );
}
