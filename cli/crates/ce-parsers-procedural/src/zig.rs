//! Tree-sitter Zig parser (`.zig`) powered by `arborium-zig`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `@import(...)` dependencies (`DependsOn`), `struct`/`enum`/`union` types (`Type`),
//! `fn` declarations (`Function`, with `main` as `EntryPoint`), and call expressions (`Calls`).

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_test_file_path,
    line_range, node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser,
    NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static ZIG_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_zig::language().into());

define_node_kinds! {
    struct ZigKinds {
        builtin_id => "BUILTINIDENTIFIER",
        container_decl => "ContainerDecl",
        fn_call_args => "FnCallArguments",
        fn_proto => "FnProto",
        identifier => "IDENTIFIER",
        string_lit => "STRINGLITERALSINGLE",
        suffix_expr => "SuffixExpr",
        var_decl => "VarDecl",
    }
}

static ZIG_KINDS: LazyLock<ZigKinds> = LazyLock::new(|| ZigKinds::from_language(&ZIG_LANGUAGE));

/// Tree-sitter Zig parser (`.zig`).
pub struct ZigParser;

impl LanguageParser for ZigParser {
    fn name(&self) -> &'static str {
        "zig"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["zig"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.zig") || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&ZIG_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = ZigWalk {
            k: &ZIG_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            is_test,
            type_stack: Vec::new(),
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

struct ZigWalk<'a, 'b> {
    k: &'static ZigKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    type_stack: Vec<(String, String)>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl ZigWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.var_decl {
            if self.try_extract_container_type(node) {
                return;
            }
        } else if kid == self.k.fn_proto {
            self.extract_function(node);
            return;
        } else if kid == self.k.suffix_expr {
            self.extract_call_or_import(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn try_extract_container_type(&mut self, node: Node<'_>) -> bool {
        let Some(container) = find_descendant_by_kid(node, self.k.container_decl) else {
            return false;
        };
        let Some(id_node) = first_child_of_kind_id(node, self.k.identifier) else {
            return false;
        };
        let name = node_text_trimmed(id_node, self.src);
        if name.is_empty() {
            return false;
        }

        let qualified = if let Some((parent, _)) = self.type_stack.last() {
            format!("{parent}.{name}")
        } else {
            name.to_owned()
        };
        let type_id = ids::type_id(self.file_path, &qualified);
        let (sl, el) = line_range(node);
        let owner_id = self
            .type_stack
            .last()
            .map_or(self.file_id, |(_, id)| id.as_str())
            .to_owned();

        let text = node_text_trimmed(container, self.src);
        let type_kind = if text.starts_with("enum") {
            "enum"
        } else if text.starts_with("union") {
            "union"
        } else {
            "struct"
        };

        if self.seen_nodes.insert(type_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("zig")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("type_kind", json!(type_kind))
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(&owner_id, &type_id, RelationshipKind::Contains);

        self.type_stack.push((qualified, type_id));
        let mut cursor = container.walk();
        for child in container.children(&mut cursor) {
            self.visit(child);
        }
        self.type_stack.pop();
        true
    }

    fn extract_function(&mut self, proto: Node<'_>) {
        let Some(id_node) = first_child_of_kind_id(proto, self.k.identifier) else {
            return;
        };
        let name = node_text_trimmed(id_node, self.src);
        if name.is_empty() {
            return;
        }

        let qualified = if let Some((parent, _)) = self.type_stack.last() {
            format!("{parent}.{name}")
        } else {
            name.to_owned()
        };
        let fn_id = ids::function_id(self.file_path, &qualified);
        let body = proto.next_named_sibling();
        let (sl, mut el) = line_range(proto);
        if let Some(b) = body {
            el = el.max(b.end_position().row as u32 + 1);
        }
        let owner_id = self
            .type_stack
            .last()
            .map_or(self.file_id, |(_, id)| id.as_str())
            .to_owned();

        if self.seen_nodes.insert(fn_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&fn_id, NodeKind::Function, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("zig")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(&owner_id, &fn_id, RelationshipKind::Contains);

        if self.type_stack.is_empty() && name == "main" {
            let ep_id = ids::entrypoint_id(self.project_name, "zig", "main");
            if self.seen_nodes.insert(ep_id.clone()) {
                self.pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("zig")
                        .with_line_range(sl, el),
                );
            }
            self.add_edge(&ep_id, &fn_id, RelationshipKind::Calls);
        }

        let prev_fn = self.current_fn.replace(fn_id);
        if let Some(b) = body {
            self.visit(b);
        }
        self.current_fn = prev_fn;
    }

    fn extract_call_or_import(&mut self, node: Node<'_>) {
        let text = node_text_trimmed(node, self.src);
        let line = node.start_position().row as u32 + 1;

        if let Some(rest) = text.strip_prefix("@import")
            && let Some(start) = rest.find('"')
            && let Some(end) = rest[start + 1..].find('"')
        {
            let target = &rest[start + 1..start + 1 + end];
            if !target.is_empty() && self.seen_imports.insert(target.to_owned()) {
                self.pf.add_unresolved(
                    UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
            return;
        }

        if find_descendant_by_kid(node, self.k.fn_call_args).is_none() {
            return;
        }
        if first_child_of_kind_id(node, self.k.builtin_id).is_some() {
            return;
        }
        if let Some(head) = text.split('(').next() {
            let short = head.rsplit('.').next().unwrap_or(head).trim();
            if !short.is_empty()
                && short.len() <= 80
                && short
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            {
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
        }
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

fn find_descendant_by_kid<'a>(node: Node<'a>, target_kid: u16) -> Option<Node<'a>> {
    if node.kind_id() == target_kid {
        return Some(node);
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if let Some(found) = find_descendant_by_kid(child, target_kid) {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_zig_imports_structs_and_entrypoint() {
        let src = r#"
const std = @import("std");

pub const OrderEngine = struct {
    pub fn process() void {
        std.debug.print("ok\n", .{});
    }
};

pub fn main() !void {
    OrderEngine.process();
}
"#;
        let ctx = ParseContext::new("src/main.zig", src);
        let pf = ZigParser.parse(&ctx).expect("Zig parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderEngine"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "process"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint && n.name == "main"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "std"));
    }
}
