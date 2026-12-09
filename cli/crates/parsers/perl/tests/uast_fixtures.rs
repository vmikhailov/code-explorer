//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-perl` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_perl::PerlPlatform;
use ce_parser_perl::files::perl;
use ce_parser_perl::projects::cpan;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ProjectRoleHint};

#[test]
fn perl_emits_structural_uast_nodes() {
    let src = r#"
package Acme::Orders;
use strict;
use warnings;
use DBI;
use parent qw(Acme::BaseController);

our $VERSION = '1.0';

sub list_orders :Path('/api/orders') {
    my ($self, $dbh) = @_;
    # fetch active orders
    my $sth = $dbh->prepare("SELECT id FROM orders WHERE active = 1");
    return $sth;
}
1;
"#;
    let ctx = ParseContext::new("lib/Acme/Orders.pm", src);
    let (arena, root) = perl::PerlParser.parse_to_uast(&ctx).expect("parse Perl");
    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 1);
    assert_eq!(arena.all_imports.len(), 1);

    let mut has_base = false;
    let mut has_path_attr = false;
    let mut has_commented_block = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::BaseTypeClause { type_ref, .. }
                    if arena.get(*type_ref).is_some_and(|tr| match &tr.payload {
                        NodePayload::TypeReference { name, .. } => {
                            arena.slice_trimmed(*name, src) == "Acme::BaseController"
                        }
                        _ => false,
                    }) =>
                {
                    has_base = true;
                }
                NodePayload::Annotation { name, .. }
                    if arena.slice_trimmed(*name, src) == "Path" =>
                {
                    has_path_attr = true;
                }
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    has_commented_block = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_base && has_path_attr && has_commented_block);
}

#[test]
fn cpanfile_makefile_and_meta_json_emit_project_uast() {
    let cpan_src = r#"
requires 'perl', '5.036';
requires 'Mojolicious', '>= 9.0';
requires 'DBI', '>= 1.64';

on 'test' => sub {
    requires 'Test::More', '>= 1.3';
};
"#;
    let (arena, root) = cpan::CpanParser
        .parse_manifest_to_uast(&ParseContext::new("orders-svc/cpanfile", cpan_src))
        .expect("cpanfile");

    let mut found_proj = false;
    let mut found_mojo = false;
    let mut found_test = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(arena.slice_trimmed(*name, cpan_src), "orders-svc");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, scope, .. } => {
                    let dn = arena.slice_trimmed(*name, cpan_src);
                    if dn == "Mojolicious" {
                        assert_eq!(*scope, DependencyScope::Runtime);
                        found_mojo = true;
                    } else if dn == "Test::More" {
                        assert_eq!(*scope, DependencyScope::Test);
                        found_test = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_mojo && found_test);

    let meta_src = r#"{
  "name": "Acme-Billing",
  "version": "0.42",
  "prereqs": {
    "runtime": { "requires": { "DBI": "1.64" } },
    "test": { "requires": { "Test2::V0": "0.000145" } }
  }
}"#;
    let (ma, mroot) = cpan::CpanParser
        .parse_manifest_to_uast(&ParseContext::new("META.json", meta_src))
        .expect("META.json");
    let mut found_meta = false;
    ma.walk_preorder_pruning(mroot, |id| {
        if let Some(n) = ma.get(id)
            && let NodePayload::ProjectDeclaration { name, .. } = &n.payload
        {
            assert_eq!(ma.slice_trimmed(*name, meta_src), "Acme-Billing");
            found_meta = true;
        }
        true
    });
    assert!(found_meta);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&PerlPlatform);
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
