//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-go` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_go::files::go;
use ce_parser_go::projects::gomod;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{NodePayload, ParameterPassingMode, ProjectRefKind, ProjectRoleHint};

#[test]
fn go_emits_typed_uast_nodes() {
    let src = r#"
package orders

import (
    "context"
    "net/http"
)

type BaseHandler struct {
    Name string `json:"name"`
}

type OrderService struct {
    BaseHandler
    Repo OrderRepo
}

type OrderRepo interface {
    FindByID(ctx context.Context, id string) error
}

func (s *OrderService) Handle(ctx context.Context, w http.ResponseWriter) error {
    if ctx == nil {
        // empty branch with comment
    }
    return s.Repo.FindByID(ctx, "123")
}
"#;
    let ctx = ParseContext::new("internal/orders/service.go", src);
    let (arena, root) = go::GoParser.parse_to_uast(&ctx).expect("parse Go");
    assert_eq!(arena.all_imports.len(), 2);
    assert_eq!(arena.all_types.len(), 3);
    assert!(arena.all_functions.len() >= 2);
    assert!(!arena.all_calls.is_empty());

    let mut has_receiver_method = false;
    let mut has_commented_block = false;
    let mut has_embedded_base = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::FunctionDeclaration {
                    name,
                    receiver_type,
                    parameters,
                    ..
                } if name.as_trimmed(src) == "Handle" => {
                    assert_eq!(receiver_type.as_trimmed(src), "OrderService");
                    let params = arena.children_of(*parameters);
                    assert_eq!(params.len(), 3);
                    assert!(matches!(
                        arena.get(params[0]).map(|n| &n.payload),
                        Some(NodePayload::ParameterDeclaration {
                            name: pn,
                            passing_mode: ParameterPassingMode::Receiver,
                            ..
                        }) if pn.as_trimmed(src) == "s"
                    ));
                    has_receiver_method = true;
                }
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    has_commented_block = true;
                }
                NodePayload::BaseTypeClause { type_ref, .. } => {
                    if let Some(tr) = arena.get(*type_ref)
                        && let NodePayload::TypeReference { name, .. } = &tr.payload
                        && name.as_trimmed(src) == "BaseHandler"
                    {
                        has_embedded_base = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_receiver_method, "Go receiver method must populate receiver_type and parameters");
    assert!(has_commented_block, "BlockStatement.has_comment must be preserved");
    assert!(has_embedded_base, "Embedded struct must emit BaseTypeClause");
}

#[test]
fn gomod_and_gowork_emit_project_and_workspace_uast() {
    let mod_src = r#"
module github.com/acme/orders

go 1.23

require (
    github.com/gin-gonic/gin v1.10.0
    gorm.io/gorm v1.25.10
)

replace github.com/acme/shared => ../shared
"#;
    let (pa, proot) = gomod::GoModParser
        .parse_manifest_to_uast(&ParseContext::new("services/orders/go.mod", mod_src))
        .expect("go.mod");

    let mut found_proj = false;
    let mut found_gin = false;
    let mut found_replace = false;
    pa.walk_preorder_pruning(proot, |id| {
        if let Some(n) = pa.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name,
                    package_name,
                    role_hint,
                    ..
                } => {
                    assert_eq!(pa.slice_trimmed(*name, mod_src), "orders");
                    assert_eq!(
                        pa.slice_trimmed(*package_name, mod_src),
                        "github.com/acme/orders"
                    );
                    assert_eq!(*role_hint, ProjectRoleHint::Unknown);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, version, .. } => {
                    if pa.slice_trimmed(*name, mod_src) == "github.com/gin-gonic/gin" {
                        assert_eq!(pa.slice_trimmed(*version, mod_src), "v1.10.0");
                        found_gin = true;
                    }
                }
                NodePayload::ProjectReference {
                    target_path, kind, ..
                } => {
                    assert_eq!(pa.slice_trimmed(*target_path, mod_src), "../shared");
                    assert_eq!(*kind, ProjectRefKind::ProjectRef);
                    found_replace = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_gin && found_replace);

    let work_src = r#"
go 1.23

use (
    ./services/orders
    ./shared
)
"#;
    let (wa, wroot) = gomod::GoModParser
        .parse_manifest_to_uast(&ParseContext::new("go.work", work_src))
        .expect("go.work");
    let mut found_ws = false;
    let mut member_count = 0usize;
    wa.walk_preorder_pruning(wroot, |id| {
        if let Some(n) = wa.get(id) {
            match &n.payload {
                NodePayload::WorkspaceDeclaration { ecosystem, .. } => {
                    assert_eq!(wa.slice_trimmed(*ecosystem, work_src), "go");
                    found_ws = true;
                }
                NodePayload::ProjectReference { kind, .. } => {
                    assert_eq!(*kind, ProjectRefKind::SolutionMember);
                    member_count += 1;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_ws);
    assert_eq!(member_count, 2);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&GoPlatform);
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
