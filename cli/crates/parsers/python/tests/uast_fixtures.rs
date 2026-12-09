//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-python` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_python::files::python;
use ce_parser_python::projects::pyproject;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ParameterPassingMode, ProjectRoleHint};

#[test]
fn python_emits_typed_uast_nodes() {
    let src = r#"
from fastapi import APIRouter
import os, sys

router = APIRouter(prefix="/orders")

class Order(BaseModel):
    __tablename__ = "orders"
    id: int

    def __init__(self, id: int):
        self.id = id

@router.get("/{order_id}")
async def get_order(order_id: int) -> Order:
    try:
        return await fetch_order(order_id)
    except ValueError as err:
        # intentionally ignored
        pass
"#;
    let ctx = ParseContext::new("app/orders.py", src);
    let (arena, root) = python::PythonParser
        .parse_to_uast(&ctx)
        .expect("parse Python");

    assert_eq!(arena.all_imports.len(), 3); // fastapi, os, sys
    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 2); // __init__, get_order

    let mut has_base = false;
    let mut has_router_get = false;
    let mut has_receiver_self = false;
    let mut has_commented_catch = false;
    let mut has_kwarg = false;

    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::TypeDeclaration { base_types, .. } if !base_types.is_empty() => {
                    has_base = true;
                }
                NodePayload::FunctionDeclaration {
                    annotations,
                    parameters,
                    ..
                } => {
                    for &aid in arena.children_of(*annotations) {
                        if let Some(an) = arena.get(aid)
                            && let NodePayload::Annotation { name, .. } = &an.payload
                            && arena.slice_trimmed(*name, src) == "router.get"
                        {
                            has_router_get = true;
                        }
                    }
                    for &pid in arena.children_of(*parameters) {
                        if let Some(pn) = arena.get(pid)
                            && let NodePayload::ParameterDeclaration {
                                name, passing_mode, ..
                            } = &pn.payload
                            && arena.slice_trimmed(*name, src) == "self"
                            && *passing_mode == ParameterPassingMode::Receiver
                        {
                            has_receiver_self = true;
                        }
                    }
                }
                NodePayload::Argument { name, .. }
                    if arena.slice_trimmed(*name, src) == "prefix" =>
                {
                    has_kwarg = true;
                }
                NodePayload::BlockStatement {
                    has_comment,
                    statements,
                } if *has_comment && statements.is_empty() => {
                    has_commented_catch = true;
                }
                _ => {}
            }
        }
        true
    });

    assert!(has_base, "class BaseModel superclass must be populated");
    assert!(has_router_get, "@router.get annotation must be attached to get_order");
    assert!(has_receiver_self, "`self` parameter must have Receiver passing_mode");
    assert!(has_kwarg, "keyword_argument `prefix=` must populate Argument.name");
    assert!(
        has_commented_catch,
        "except block with `# comment` + `pass` must have has_comment=true and empty statements"
    );
}

#[test]
fn pyproject_requirements_setup_and_pipfile_emit_manifest_uast() {
    let pyproject_src = r#"
[project]
name = "orders-api"
version = "0.2.0"
requires-python = ">=3.12"
dependencies = [
    "fastapi>=0.115.0",
    "sqlalchemy[asyncio]>=2.0",
]

[project.optional-dependencies]
test = ["pytest>=8.0"]
"#;
    let (pa, proot) = pyproject::PyprojectParser
        .parse_manifest_to_uast(&ParseContext::new("services/orders/pyproject.toml", pyproject_src))
        .expect("pyproject.toml");
    let mut found_proj = false;
    let mut found_fastapi = false;
    let mut found_pytest = false;
    pa.walk_preorder_pruning(proot, |id| {
        if let Some(n) = pa.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(pa.slice_trimmed(*name, pyproject_src), "orders-api");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, scope, .. } => {
                    let s = pa.slice_trimmed(*name, pyproject_src);
                    if s == "fastapi" {
                        assert_eq!(*scope, DependencyScope::Runtime);
                        found_fastapi = true;
                    } else if s == "pytest" {
                        assert_eq!(*scope, DependencyScope::Test);
                        found_pytest = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_fastapi && found_pytest);

    let req_src = "flask==3.0.0\n# comment\npsycopg2-binary>=2.9\n";
    let (ra, rroot) = pyproject::PyprojectParser
        .parse_manifest_to_uast(&ParseContext::new("requirements.txt", req_src))
        .expect("requirements.txt");
    let mut dep_count = 0;
    ra.walk_preorder_pruning(rroot, |id| {
        if let Some(n) = ra.get(id)
            && matches!(n.payload, NodePayload::PackageDependency { .. })
        {
            dep_count += 1;
        }
        true
    });
    assert_eq!(dep_count, 2);

    let pipfile_src = "[packages]\ndjango = \"*\"\n[dev-packages]\npytest = \">=8\"\n";
    let (pfa, pfroot) = pyproject::PyprojectParser
        .parse_manifest_to_uast(&ParseContext::new("Pipfile", pipfile_src))
        .expect("Pipfile");
    let mut pf_deps = 0;
    pfa.walk_preorder_pruning(pfroot, |id| {
        if let Some(n) = pfa.get(id)
            && matches!(n.payload, NodePayload::PackageDependency { .. })
        {
            pf_deps += 1;
        }
        true
    });
    assert_eq!(pf_deps, 2);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&PythonPlatform);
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
fn plain_python_string_does_not_allocate_orphan_literal() {
    let src = "x = \"hello\"\n";
    let ctx = ParseContext::new("plain.py", src);
    let (arena, _root) = python::PythonParser
        .parse_to_uast(&ctx)
        .expect("parse Python");
    let lit_count = arena
        .nodes
        .iter()
        .filter(|n| matches!(n.payload, NodePayload::LiteralExpression { .. }))
        .count();
    assert_eq!(
        lit_count, 1,
        "expected 1 LiteralExpression without orphan string_content node, got {lit_count}"
    );
}

#[test]
fn python_chained_comparison_typed_splats_and_concat_fstring() {
    let src = "def f(x, /, *args: int, y=1, **kwargs: str):\n    ok = a < b == c\n    msg = \"hi \" f\"{x}\"\n";
    let ctx = ParseContext::new("edges.py", src);
    let (arena, root) = python::PythonParser
        .parse_to_uast(&ctx)
        .expect("parse Python");

    let mut params = Vec::new();
    let mut ops = Vec::new();
    let mut has_interp = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ParameterDeclaration {
                    name, passing_mode, ..
                } => {
                    params.push((arena.slice_trimmed(*name, src).to_owned(), *passing_mode));
                }
                NodePayload::BinaryExpression { operator, .. } => {
                    ops.push(arena.slice_trimmed(*operator, src).to_owned());
                }
                NodePayload::InterpolatedStringExpression { .. } => {
                    has_interp = true;
                }
                _ => {}
            }
        }
        true
    });

    assert_eq!(
        params,
        vec![
            ("x".to_owned(), ParameterPassingMode::Value),
            ("args".to_owned(), ParameterPassingMode::VariadicArgs),
            ("y".to_owned(), ParameterPassingMode::Value),
            ("kwargs".to_owned(), ParameterPassingMode::VariadicKwargs),
        ]
    );
    assert!(ops.contains(&"<".to_owned()) && ops.contains(&"==".to_owned()), "ops={ops:?}");
    assert!(has_interp, "expected InterpolatedStringExpression for concatenated f-string");
}
