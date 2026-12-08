//! Tree-sitter Lua parser (`.lua`) powered by `arborium-lua`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `require(...)` dependencies (`DependsOn`), functions and module methods (`Function`),
//! outbound HTTP URLs (`ExternalService`), and call expressions (`Calls`).

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, emit_external_service_call, extract_file_node, ids, is_test_file_path,
    line_range, node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser,
    NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static LUA_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_lua::language().into());

define_node_kinds! {
    struct LuaKinds {
        function_call => "function_call",
        function_declaration => "function_declaration",
        string => "string",
    }
}

static LUA_KINDS: LazyLock<LuaKinds> = LazyLock::new(|| LuaKinds::from_language(&LUA_LANGUAGE));

/// Tree-sitter Lua parser (`.lua`).
pub struct LuaParser;

impl LanguageParser for LuaParser {
    fn name(&self) -> &'static str {
        "lua"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["lua"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_spec.lua")
            || lower.ends_with("_test.lua")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&LUA_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);

        let mut walk = LuaWalk {
            k: &LUA_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            is_test,
            current_fn: None,
            seen_nodes: FxHashSet::default(),
            seen_edges: FxHashSet::default(),
            seen_imports: FxHashSet::default(),
            seen_calls: FxHashSet::default(),
            pf: &mut pf,
        };
        walk.visit(tree.root_node());
        Ok(pf)
    }
}

struct LuaWalk<'a, 'b> {
    k: &'static LuaKinds,
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    is_test: bool,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl LuaWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.function_declaration {
            self.extract_function(node);
            return;
        }
        if kid == self.k.function_call {
            self.extract_call(node);
        } else if kid == self.k.string {
            self.check_http_url_literal(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn extract_function(&mut self, node: Node<'_>) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let full_name = node_text_trimmed(name_node, self.src);
        if full_name.is_empty() {
            return;
        }
        let short = full_name
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(full_name)
            .trim();
        let fn_id = ids::function_id(self.file_path, full_name);
        let (sl, el) = line_range(node);
        if self.seen_nodes.insert(fn_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&fn_id, NodeKind::Function, short)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("lua")
                    .with_symbol(full_name)
                    .with_line_range(sl, el)
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(self.file_id, &fn_id, RelationshipKind::Contains);

        let prev_fn = self.current_fn.replace(fn_id);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
        self.current_fn = prev_fn;
    }

    fn extract_call(&mut self, node: Node<'_>) {
        let Some(name_node) = node.child_by_field_name("name") else {
            return;
        };
        let callee = node_text_trimmed(name_node, self.src);
        let line = node.start_position().row as u32 + 1;

        if callee == "require" {
            if let Some(args) = node.child_by_field_name("arguments") {
                let raw = node_text_trimmed(args, self.src)
                    .trim_matches(|c| matches!(c, '(' | ')' | ' ' | '"' | '\''));
                if !raw.is_empty() && self.seen_imports.insert(raw.to_owned()) {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(self.file_id, raw, RelationshipKind::DependsOn)
                            .with_line(line),
                    );
                }
            }
            return;
        }

        let short = callee.rsplit(['.', ':']).next().unwrap_or(callee).trim();
        if short.is_empty() || short.len() > 80 {
            return;
        }
        let src_id = self
            .current_fn
            .as_deref()
            .unwrap_or(self.file_id)
            .to_owned();
        if self.seen_calls.insert((src_id.clone(), short.to_owned())) {
            self.pf.add_unresolved(
                UnresolvedRef::new(&src_id, short, RelationshipKind::Calls).with_line(line),
            );
        }
    }

    fn check_http_url_literal(&mut self, node: Node<'_>) {
        let raw = node_text_trimmed(node, self.src).trim_matches(|c| c == '"' || c == '\'');
        if !(raw.starts_with("http://") || raw.starts_with("https://")) {
            return;
        }
        let Some(parsed) = ce_parsers_shared::uri::parse_uri(raw) else {
            return;
        };
        let host = match parsed.port {
            Some(p) => format!("{}:{p}", parsed.host),
            None => parsed.host.to_owned(),
        };
        let src_id = self
            .current_fn
            .as_deref()
            .unwrap_or(self.file_id)
            .to_owned();
        let line = node.start_position().row as u32 + 1;
        emit_external_service_call(self.pf, self.file_path, &src_id, &host, "HTTP", raw, line);
    }

    fn add_edge(&mut self, from: &str, to: &str, kind: RelationshipKind) {
        if self
            .seen_edges
            .insert((from.to_owned(), to.to_owned(), kind))
        {
            self.pf.add_edge(ExtractedEdge::new(from, to, kind));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lua_requires_functions_and_http() {
        let src = r#"
local http = require("resty.http")
local M = {}

function M.proxy_request(ctx)
  local client = http.new()
  return client:request_uri("https://upstream.internal:8080/api")
end

return M
"#;
        let ctx = ParseContext::new("nginx/proxy.lua", src);
        let pf = LuaParser.parse(&ctx).expect("Lua parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "proxy_request"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "upstream.internal:8080"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "resty.http"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "request_uri"));
    }
}
