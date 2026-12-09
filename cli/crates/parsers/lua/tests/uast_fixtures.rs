//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-lua` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_lua::LuaPlatform;
use ce_parser_lua::files::lua;
use ce_parser_lua::projects::rockspec;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload};

#[test]
fn lua_emits_structural_uast_nodes() {
    let src = r#"
local http = require("resty.http")
local M = {}

function M.proxy_request(ctx)
  -- forward request upstream
  local client = http.new()
  return client:request_uri("https://upstream.internal:8080/api")
end

return M
"#;
    let ctx = ParseContext::new("nginx/proxy.lua", src);
    let (arena, root) = lua::LuaParser.parse_to_uast(&ctx).expect("parse Lua");
    assert_eq!(arena.all_imports.len(), 1);
    assert_eq!(arena.all_functions.len(), 1);

    let mut found_import = false;
    let mut found_call = false;
    let mut found_commented_block = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ImportDeclaration { source, alias, .. } => {
                    assert_eq!(arena.slice_trimmed(*source, src), "resty.http");
                    assert_eq!(arena.slice_trimmed(*alias, src), "http");
                    found_import = true;
                }
                NodePayload::CallExpression { method, .. }
                    if arena.slice_trimmed(*method, src) == "request_uri" =>
                {
                    found_call = true;
                }
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    found_commented_block = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_import && found_call && found_commented_block);
}

#[test]
fn rockspec_emits_project_uast() {
    let src = r#"
package = "acme-proxy"
version = "1.0-1"
dependencies = {
  "lua >= 5.1",
  "luasocket >= 3.0",
  "lua-cjson >= 2.1"
}
test_dependencies = {
  "busted >= 2.0"
}
build = {
  type = "builtin",
  modules = {
    ["acme.proxy"] = "src/proxy.lua"
  }
}
"#;
    let (arena, root) = rockspec::RockspecParser
        .parse_manifest_to_uast(&ParseContext::new("acme-proxy-1.0-1.rockspec", src))
        .expect("rockspec");

    let mut found_proj = false;
    let mut found_socket = false;
    let mut found_busted = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration { name, .. } => {
                    assert_eq!(arena.slice_trimmed(*name, src), "acme-proxy");
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, scope, .. } => {
                    let dn = arena.slice_trimmed(*name, src);
                    if dn == "luasocket" {
                        assert_eq!(*scope, DependencyScope::Runtime);
                        found_socket = true;
                    } else if dn == "busted" {
                        assert_eq!(*scope, DependencyScope::Test);
                        found_busted = true;
                    }
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_socket && found_busted);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&LuaPlatform);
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
