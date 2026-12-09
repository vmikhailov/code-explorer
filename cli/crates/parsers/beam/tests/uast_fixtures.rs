//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-beam` (zero `std::fs`).

use ce_parser_beam::BeamPlatform;
use ce_parser_beam::files::{elixir, erlang};
use ce_parser_beam::projects::mix::MixProjectParser;
use ce_parser_common::CommonPlatform;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{CallSyntaxKind, DependencyScope, NodePayload, ProjectRoleHint};

#[test]
fn elixir_emits_modules_imports_functions_pipes_and_effects() {
    let src = r#"
defmodule Acme.Orders do
  use Ecto.Schema
  alias Acme.Billing

  schema "orders" do
    field :total, :integer
  end

  def create_order(params) do
    with {:ok, order} <- validate(params) do
      order
      |> Billing.record()
    end
  end

  defp validate(params) do
    # check params
    {:ok, params}
  end
end
"#;
    let ctx = ParseContext::new("lib/acme/orders.ex", src);
    let (arena, root) = elixir::ElixirParser.parse_to_uast(&ctx).expect("parse Elixir");
    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_imports.len(), 2);
    assert_eq!(arena.all_functions.len(), 2);
    assert!(!arena.all_calls.is_empty());

    let mut found_pipe = false;
    let mut found_effect = false;
    let mut found_comment = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::CallExpression { kind, .. } if *kind == CallSyntaxKind::Pipe => {
                    found_pipe = true;
                }
                NodePayload::EffectBlock { .. } => found_effect = true,
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    found_comment = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_pipe && found_effect && found_comment);
}

#[test]
fn erlang_emits_module_behaviour_records_imports_and_functions() {
    let src = r#"
-module(order_worker).
-behaviour(gen_server).
-include_lib("kernel/include/logger.hrl").
-record(order, {id, total}).

handle_call(fetch, _From, State) ->
    httpc:request("https://warehouse.internal/stock"),
    {reply, ok, State}.
"#;
    let ctx = ParseContext::new("src/order_worker.erl", src);
    let (arena, root) = erlang::ErlangParser.parse_to_uast(&ctx).expect("parse Erlang");
    assert_eq!(arena.all_imports.len(), 1);
    assert_eq!(arena.all_types.len(), 2);
    assert_eq!(arena.all_functions.len(), 1);
    assert!(!arena.all_calls.is_empty());

    let mut found_beh = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::BaseTypeClause { type_ref, .. } = &n.payload
            && let Some(tr) = arena.get(*type_ref)
            && let NodePayload::TypeReference { name, .. } = &tr.payload
            && arena.slice_trimmed(*name, src) == "gen_server"
        {
            found_beh = true;
        }
        true
    });
    assert!(found_beh);
}

#[test]
fn mix_and_rebar_emit_project_uast() {
    let mix_src = r#"
defmodule Acme.MixProject do
  use Mix.Project

  def project do
    [
      app: :acme_orders,
      version: "0.2.0",
      elixir: "~> 1.16",
      deps: deps()
    ]
  end

  defp deps do
    [
      {:phoenix, "~> 1.7.10"},
      {:ecto_sql, "~> 3.11"},
      {:ex_machina, "~> 2.7", only: :test}
    ]
  end
end
"#;
    let (ma, mroot) = MixProjectParser
        .parse_manifest_to_uast(&ParseContext::new("mix.exs", mix_src))
        .expect("mix.exs");
    let mut found_proj = false;
    let mut found_phoenix = false;
    let mut found_test_dep = false;
    ma.walk_preorder_pruning(mroot, |id| {
        if let Some(n) = ma.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(ma.slice_trimmed(*name, mix_src), "acme_orders");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_proj = true;
                }
                NodePayload::PackageDependency {
                    name,
                    version,
                    scope,
                    ..
                } => {
                    let pname = ma.slice_trimmed(*name, mix_src);
                    if pname == "phoenix" {
                        assert_eq!(ma.slice_trimmed(*version, mix_src), "~> 1.7.10");
                        found_phoenix = true;
                    } else if pname == "ex_machina" {
                        assert_eq!(*scope, DependencyScope::Test);
                        found_test_dep = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_phoenix && found_test_dep);

    let rebar_src = r#"
{erl_opts, [debug_info]}.
{deps, [
    {cowboy, "2.10.0"},
    {jsx, "3.1.0"}
]}.
"#;
    let (ra, rroot) = MixProjectParser
        .parse_manifest_to_uast(&ParseContext::new("services/gateway/rebar.config", rebar_src))
        .expect("rebar.config");
    let mut found_rebar_proj = false;
    let mut found_cowboy = false;
    ra.walk_preorder_pruning(rroot, |id| {
        if let Some(n) = ra.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(ra.slice_trimmed(*name, rebar_src), "gateway");
                    assert_eq!(*role_hint, ProjectRoleHint::Service);
                    found_rebar_proj = true;
                }
                NodePayload::PackageDependency { name, version, .. }
                    if ra.slice_trimmed(*name, rebar_src) == "cowboy" =>
                {
                    assert_eq!(ra.slice_trimmed(*version, rebar_src), "2.10.0");
                    found_cowboy = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_rebar_proj && found_cowboy);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&BeamPlatform);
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
