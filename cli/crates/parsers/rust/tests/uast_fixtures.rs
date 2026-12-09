//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-rust` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_rust::RustPlatform;
use ce_parser_rust::files::rust;
use ce_parser_rust::projects::cargo;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ProjectRefKind, ProjectRoleHint, PropertySheetKind};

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
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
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
