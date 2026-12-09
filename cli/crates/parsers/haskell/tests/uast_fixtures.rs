//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-haskell` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_haskell::HaskellPlatform;
use ce_parser_haskell::files::haskell;
use ce_parser_haskell::projects::cabal;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ProjectRoleHint};

#[test]
fn haskell_emits_module_imports_types_functions_and_effect_block() {
    let src = r#"
module Acme.Orders where

import Data.Text (Text)
import Network.HTTP.Simple

data Order = Order Int Text

fetchOrders :: IO ()
fetchOrders = do
  let url = "https://orders.internal/v1"
  putStrLn url

main :: IO ()
main = fetchOrders
"#;
    let ctx = ParseContext::new("src/Acme/Orders.hs", src);
    let (arena, root) = haskell::HaskellParser
        .parse_to_uast(&ctx)
        .expect("parse Haskell");

    assert_eq!(arena.all_imports.len(), 2);
    assert_eq!(arena.all_types.len(), 1);
    assert!(arena.all_functions.len() >= 2);

    let mut has_ns = false;
    let mut has_effect = false;
    let mut has_url = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::NamespaceDeclaration { name, .. } => {
                    if arena.slice_trimmed(*name, src) == "Acme.Orders" {
                        has_ns = true;
                    }
                }
                NodePayload::EffectBlock { .. } => {
                    has_effect = true;
                }
                NodePayload::LiteralExpression { value, .. } => {
                    if arena.slice_trimmed(*value, src).contains("orders.internal") {
                        has_url = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_ns, "module header must lower to NamespaceDeclaration");
    assert!(has_effect, "do block must lower to EffectBlock");
    assert!(has_url, "URL string must lower to LiteralExpression");
}

#[test]
fn cabal_and_cabal_project_emit_project_and_workspace_uast() {
    let cabal_src = r#"
cabal-version: 3.0
name:          acme-orders
version:       0.1.0.0

library
  hs-source-dirs: src
  build-depends:
    base >= 4.18,
    servant-server ^>= 0.20,
    text

test-suite acme-orders-test
  build-depends:
    hspec >= 2.11
"#;
    let (arena, root) = cabal::CabalParser
        .parse_manifest_to_uast(&ParseContext::new("acme-orders.cabal", cabal_src))
        .expect("parse cabal");

    let mut found_proj = false;
    let mut found_servant = false;
    let mut found_hspec_test = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(arena.slice_trimmed(*name, cabal_src), "acme-orders");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, scope, .. } => {
                    let pkg = arena.slice_trimmed(*name, cabal_src);
                    if pkg == "servant-server" && *scope == DependencyScope::Runtime {
                        found_servant = true;
                    }
                    if pkg == "hspec" && *scope == DependencyScope::Test {
                        found_hspec_test = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_servant && found_hspec_test);

    let proj_src = "packages:\n  ./core\n  ./api\n";
    let (wa, wroot) = cabal::CabalParser
        .parse_manifest_to_uast(&ParseContext::new("cabal.project", proj_src))
        .expect("parse cabal.project");
    let mut found_ws = false;
    let mut member_count = 0usize;
    wa.walk_preorder_pruning(wroot, |id| {
        if let Some(n) = wa.get(id) {
            match &n.payload {
                NodePayload::WorkspaceDeclaration { .. } => found_ws = true,
                NodePayload::ProjectReference { .. } => member_count += 1,
                _ => {}
            }
        }
        true
    });
    assert!(found_ws && member_count == 2);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&HaskellPlatform);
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
