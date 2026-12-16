//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-ruby` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_ruby::RubyPlatform;
use ce_parser_ruby::files::ruby;
use ce_parser_ruby::projects::gemfile;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ProjectRoleHint};

#[test]
fn ruby_emits_structural_uast_nodes() {
    let src = r#"
require 'json'
require_relative 'base_worker'

module Orders
  class SyncWorker < ApplicationJob
    include Sidekiq::Worker

    def perform(order_id)
      begin
        Faraday.get('https://api.example.com/orders')
      rescue StandardError => e
        # intentionally ignored
      end
    end
  end
end
"#;
    let ctx = ParseContext::new("app/workers/sync_worker.rb", src);
    let (arena, root) = ruby::RubyParser.parse_to_uast(&ctx).expect("parse Ruby");
    assert_eq!(arena.all_types.len(), 2);
    assert_eq!(arena.all_functions.len(), 1);
    assert_eq!(arena.all_imports.len(), 2);

    let mut has_base = false;
    let mut has_mixin = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::BaseTypeClause {
                type_ref,
                is_interface,
            } = &n.payload
            && let Some(tr) = arena.get(*type_ref)
            && let NodePayload::TypeReference { name, .. } = &tr.payload
        {
            let nm = arena.slice_trimmed(*name, src);
            if nm == "ApplicationJob" && !is_interface {
                has_base = true;
            }
            if nm == "Sidekiq::Worker" && *is_interface {
                has_mixin = true;
            }
        }
        true
    });
    assert!(has_base && has_mixin);
}

#[test]
fn gemfile_and_gemspec_emit_project_uast() {
    let gemfile_src = r#"
source 'https://rubygems.org'
ruby '3.3.0'

gem 'rails', '~> 7.1'
gem 'sidekiq', '~> 7.2'

group :development, :test do
  gem 'rspec-rails'
end
"#;
    let (arena, root) = gemfile::GemfileParser
        .parse_manifest_to_uast(&ParseContext::new("billing/Gemfile", gemfile_src))
        .expect("Gemfile");

    let mut found_proj = false;
    let mut found_rails = false;
    let mut found_rspec = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(arena.slice_trimmed(*name, gemfile_src), "billing");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, scope, .. } => {
                    let dn = arena.slice_trimmed(*name, gemfile_src);
                    if dn == "rails" {
                        assert_eq!(*scope, DependencyScope::Runtime);
                        found_rails = true;
                    } else if dn == "rspec-rails" {
                        assert_eq!(*scope, DependencyScope::Dev);
                        found_rspec = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_rails && found_rspec);

    let gemspec_src = r#"
Gem::Specification.new do |spec|
  spec.name = "acme_sdk"
  spec.version = "1.2.0"
  spec.add_runtime_dependency "faraday", "~> 2.0"
  spec.add_development_dependency "rspec", "~> 3.12"
end
"#;
    let (ga, groot) = gemfile::GemfileParser
        .parse_manifest_to_uast(&ParseContext::new("acme_sdk.gemspec", gemspec_src))
        .expect("gemspec");
    let mut found_spec = false;
    ga.walk_preorder_pruning(groot, |id| {
        if let Some(n) = ga.get(id)
            && let NodePayload::ProjectDeclaration { name, .. } = &n.payload
        {
            assert_eq!(ga.slice_trimmed(*name, gemspec_src), "acme_sdk");
            found_spec = true;
        }
        true
    });
    assert!(found_spec);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&RubyPlatform);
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
fn podspec_resolves_to_ruby_parser_and_emits_uast() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&RubyPlatform);
    assert_eq!(
        reg.get_for_path("ios/AcmeSdk.podspec").map(|p| p.id()),
        Some(ruby::ID)
    );
    let src = "Pod::Spec.new do |spec|\n  spec.name = 'AcmeSdk'\n  spec.dependency 'Alamofire', '~> 5.9'\nend\n";
    let (arena, _) = ruby::RubyParser
        .parse_to_uast(&ParseContext::new("ios/AcmeSdk.podspec", src))
        .expect("parse podspec");
    assert!(!arena.all_calls.is_empty());
}
