//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-dart` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_dart::DartPlatform;
use ce_parser_dart::files::dart;
use ce_parser_dart::projects::pubspec;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ProjectRoleHint};

#[test]
fn dart_emits_structural_uast_nodes() {
    let src = r#"
import 'package:flutter/material.dart';
import 'package:shelf_router/shelf_router.dart';

abstract class BaseService {}
mixin LoggingMixin {}

class OrdersController extends BaseService with LoggingMixin {
  Future<void> fetchOrders() async {
    try {
      await http.get(Uri.parse('https://orders.internal:8443/v1/list'));
    } catch (e) {
      // handled
    }
  }
}

void main() {
  final ctrl = OrdersController();
  ctrl.fetchOrders();
}
"#;
    let ctx = ParseContext::new("lib/orders_controller.dart", src);
    let (arena, root) = dart::DartParser.parse_to_uast(&ctx).expect("parse Dart");
    assert_eq!(arena.all_types.len(), 3);
    assert_eq!(arena.all_functions.len(), 2);
    assert_eq!(arena.all_imports.len(), 2);

    let mut has_commented_block = false;
    let mut has_call = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    has_commented_block = true;
                }
                NodePayload::CallExpression { method, .. }
                    if arena.slice_trimmed(*method, src) == "fetchOrders" =>
                {
                    has_call = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_commented_block);
    assert!(has_call);
}

#[test]
fn pubspec_yaml_emits_project_uast() {
    let src = r#"
name: acme_mobile
version: 1.0.0+1
environment:
  sdk: '>=3.4.0 <4.0.0'
dependencies:
  flutter:
    sdk: flutter
  http: ^1.2.0
  core_kit:
    path: ../core_kit
dev_dependencies:
  flutter_test:
    sdk: flutter
flutter:
  uses-material-design: true
"#;
    let (arena, root) = pubspec::PubspecParser
        .parse_manifest_to_uast(&ParseContext::new("pubspec.yaml", src))
        .expect("pubspec.yaml");

    let mut found_proj = false;
    let mut found_http = false;
    let mut found_ref = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(arena.slice_trimmed(*name, src), "acme_mobile");
                    assert_eq!(*role_hint, ProjectRoleHint::Application);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, scope, .. }
                    if arena.slice_trimmed(*name, src) == "http" =>
                {
                    assert_eq!(*scope, DependencyScope::Runtime);
                    found_http = true;
                }
                NodePayload::ProjectReference { target_path, .. }
                    if arena.slice_trimmed(*target_path, src) == "../core_kit" =>
                {
                    found_ref = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_http && found_ref);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&DartPlatform);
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
