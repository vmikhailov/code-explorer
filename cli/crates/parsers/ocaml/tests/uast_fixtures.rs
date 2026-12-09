//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-ocaml` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_ocaml::OcamlPlatform;
use ce_parser_ocaml::files::ocaml;
use ce_parser_ocaml::projects::dune;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ProjectRoleHint, TypeSyntaxKind};

#[test]
fn ocaml_emits_imports_modules_types_functions_and_urls() {
    let src = r#"
open Lwt.Syntax

module Orders = struct
  type order = { id : string; total : int }
  type status = Pending | Paid

  let fetch_orders () =
    let _url = "https://billing.internal/v1/orders" in
    Lwt.return_unit
end
"#;
    let ctx = ParseContext::new("lib/orders.ml", src);
    let (arena, root) = ocaml::OcamlParser
        .parse_to_uast(&ctx)
        .expect("parse OCaml");

    assert_eq!(arena.all_imports.len(), 1);
    assert!(arena.all_types.len() >= 3);
    assert!(!arena.all_functions.is_empty());

    let mut has_record = false;
    let mut has_sum = false;
    let mut has_url = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::TypeDeclaration { kind, name, .. } => {
                    let tname = arena.slice_trimmed(*name, src);
                    if tname == "order" && *kind == TypeSyntaxKind::Record {
                        has_record = true;
                    }
                    if tname == "status" && *kind == TypeSyntaxKind::SumType {
                        has_sum = true;
                    }
                }
                NodePayload::LiteralExpression { value, .. } => {
                    if arena.slice_trimmed(*value, src).contains("billing.internal") {
                        has_url = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_record && has_sum && has_url);
}

#[test]
fn dune_project_and_opam_emit_project_uast() {
    let dune_src = r#"
(lang dune 3.12)
(name acme_orders)
(package
  (name acme_orders)
  (depends
    ocaml
    (dream (>= 1.0))
    (alcotest :with-test)))
"#;
    let (arena, root) = dune::DuneParser
        .parse_manifest_to_uast(&ParseContext::new("dune-project", dune_src))
        .expect("parse dune-project");
    let mut found_proj = false;
    let mut found_dream = false;
    let mut found_alcotest = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(arena.slice_trimmed(*name, dune_src), "acme_orders");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, scope, .. } => {
                    let pkg = arena.slice_trimmed(*name, dune_src);
                    if pkg == "dream" && *scope == DependencyScope::Runtime {
                        found_dream = true;
                    }
                    if pkg == "alcotest" && *scope == DependencyScope::Test {
                        found_alcotest = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_dream && found_alcotest);

    let opam_src = r#"
opam-version: "2.0"
name: "acme_core"
version: "0.2.0"
depends: [
  "ocaml" {>= "5.1"}
  "lwt"
  "alcotest" {with-test}
]
"#;
    let (oa, oroot) = dune::DuneParser
        .parse_manifest_to_uast(&ParseContext::new("acme_core.opam", opam_src))
        .expect("parse opam");
    let mut found_opam = false;
    let mut found_lwt = false;
    oa.walk_preorder_pruning(oroot, |id| {
        if let Some(n) = oa.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration { name, .. } => {
                    assert_eq!(oa.slice_trimmed(*name, opam_src), "acme_core");
                    found_opam = true;
                }
                NodePayload::PackageDependency { name, .. } => {
                    if oa.slice_trimmed(*name, opam_src) == "lwt" {
                        found_lwt = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_opam && found_lwt);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&OcamlPlatform);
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
