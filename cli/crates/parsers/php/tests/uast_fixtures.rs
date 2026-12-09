//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-php` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_php::PhpPlatform;
use ce_parser_php::files::php;
use ce_parser_php::projects::composer;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ProjectRoleHint};

#[test]
fn php_emits_structural_uast_nodes() {
    let src = r#"<?php
namespace Acme\Orders;

use Illuminate\Support\Facades\Route;
use App\Models\Order;

#[Route('/api/orders')]
class OrdersController extends BaseController implements OrderContract
{
    private string $prefix = '/v1';

    #[Route('/list', methods: ['GET'])]
    public function listOrders(int $limit = 10): array
    {
        try {
            return Order::where('active', true)->take($limit)->get();
        } catch (\Throwable $e) {
            /* ignored */
        }
    }
}
"#;
    let ctx = ParseContext::new("app/Http/Controllers/OrdersController.php", src);
    let (arena, root) = php::PhpParser.parse_to_uast(&ctx).expect("parse PHP");
    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 1);
    assert_eq!(arena.all_imports.len(), 2);

    let mut has_commented_block = false;
    let mut has_route_annotation = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    has_commented_block = true;
                }
                NodePayload::Annotation { name, .. }
                    if arena.slice_trimmed(*name, src) == "Route" =>
                {
                    has_route_annotation = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_commented_block, "BlockStatement.has_comment must be preserved");
    assert!(has_route_annotation, "PHP 8 #[Route] attribute must be lowered to Annotation");
}

#[test]
fn composer_json_emits_project_uast() {
    let src = r#"{
  "name": "acme/orders-api",
  "type": "project",
  "require": {
    "php": "^8.3",
    "laravel/framework": "^11.0",
    "guzzlehttp/guzzle": "^7.8"
  },
  "require-dev": {
    "phpunit/phpunit": "^11.0"
  }
}"#;
    let (arena, root) = composer::ComposerParser
        .parse_manifest_to_uast(&ParseContext::new("composer.json", src))
        .expect("composer.json");

    let mut found_proj = false;
    let mut found_laravel = false;
    let mut found_phpunit = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name,
                    package_name,
                    role_hint,
                    ..
                } => {
                    assert_eq!(arena.slice_trimmed(*name, src), "orders-api");
                    assert_eq!(arena.slice_trimmed(*package_name, src), "acme/orders-api");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, scope, .. } => {
                    let dn = arena.slice_trimmed(*name, src);
                    if dn == "laravel/framework" {
                        assert_eq!(*scope, DependencyScope::Runtime);
                        found_laravel = true;
                    } else if dn == "phpunit/phpunit" {
                        assert_eq!(*scope, DependencyScope::Dev);
                        found_phpunit = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_laravel && found_phpunit);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&PhpPlatform);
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
