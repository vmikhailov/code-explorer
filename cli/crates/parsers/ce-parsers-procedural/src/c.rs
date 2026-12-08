//! Tree-sitter C parser (`.c`, `.h`) powered by `tree-sitter-c`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `#include` dependencies, `struct`/`union`/`enum`/`typedef` types, functions (definitions &
//! declarations), preprocessor function macros, and call expressions.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_test_file_path,
    line_range, node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser,
    NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static C_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_c::LANGUAGE.into());

define_node_kinds! {
    struct CKinds {
        call_expression => "call_expression",
        enum_specifier => "enum_specifier",
        field_identifier => "field_identifier",
        function_declarator => "function_declarator",
        function_definition => "function_definition",
        identifier => "identifier",
        preproc_function_def => "preproc_function_def",
        preproc_include => "preproc_include",
        string_literal => "string_literal",
        struct_specifier => "struct_specifier",
        system_lib_string => "system_lib_string",
        type_definition => "type_definition",
        type_identifier => "type_identifier",
        union_specifier => "union_specifier",
    }
}

static C_KINDS: LazyLock<CKinds> = LazyLock::new(|| CKinds::from_language(&C_LANGUAGE));

/// Tree-sitter C parser (`.c`, `.h`).
pub struct CParser;

impl LanguageParser for CParser {
    fn name(&self) -> &'static str {
        "c"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["c", "h"]
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&C_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = is_test_file_path(ctx.file_path);

        let mut walk = CWalk {
            k: &C_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            is_test,
            current_fn: None,
            seen_nodes: FxHashSet::default(),
            seen_edges: FxHashSet::default(),
            seen_includes: FxHashSet::default(),
            seen_calls: FxHashSet::default(),
            pf: &mut pf,
        };

        walk.visit(tree.root_node());
        Ok(pf)
    }
}

struct CWalk<'a, 'b> {
    k: &'static CKinds,
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    is_test: bool,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_includes: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> CWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn add_edge_once(&mut self, from: &str, to: &str, kind: RelationshipKind) {
        let key = (from.to_owned(), to.to_owned(), kind);
        if self.seen_edges.insert(key) {
            self.pf.add_edge(ExtractedEdge::new(from, to, kind));
        }
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = self.k;
        let kid = node.kind_id();

        if kid == k.preproc_include {
            self.handle_include(node);
            return;
        }
        if kid == k.struct_specifier || kid == k.union_specifier || kid == k.enum_specifier {
            self.handle_tag_type(node);
        } else if kid == k.type_definition {
            self.handle_typedef(node);
        } else if kid == k.function_definition {
            self.handle_function_def(node);
            return;
        } else if kid == k.preproc_function_def {
            self.handle_macro_fn(node);
            return;
        } else if kid == k.call_expression {
            self.handle_call(node);
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_include(&mut self, node: Node<'_>) {
        let k = self.k;
        let Some(path_node) = node
            .child_by_field_name("path")
            .or_else(|| first_child_of_kind_id(node, k.string_literal))
            .or_else(|| first_child_of_kind_id(node, k.system_lib_string))
        else {
            return;
        };
        let raw = node_text_trimmed(path_node, self.src);
        let inc = raw.trim_matches(|c| matches!(c, '"' | '<' | '>'));
        if !inc.is_empty() && self.seen_includes.insert(inc.to_owned()) {
            let (line, _) = line_range(node);
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, inc, RelationshipKind::DependsOn).with_line(line),
            );
        }
    }

    fn handle_tag_type(&mut self, node: Node<'_>) {
        let k = self.k;
        // Only emit definitions (those with a body/enumerator list) to avoid duplicating forward refs
        if node.child_by_field_name("body").is_none() {
            return;
        }
        let Some(name_node) = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.type_identifier))
        else {
            return;
        };
        let name = node_text_trimmed(name_node, self.src);
        if name.is_empty() {
            return;
        }
        let kid = node.kind_id();
        let type_kind = if kid == k.union_specifier {
            "union"
        } else if kid == k.enum_specifier {
            "enum"
        } else {
            "struct"
        };
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, name);
        let tnode = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("c")
            .with_symbol(name)
            .with_line_range(start, end)
            .with_prop("type_kind", json!(type_kind))
            .with_prop("is_test", json!(self.is_test));
        if self.add_node_once(tnode) {
            self.add_edge_once(self.file_id, &type_id, RelationshipKind::Contains);
        }
    }

    fn handle_typedef(&mut self, node: Node<'_>) {
        let Some(decl) = node.child_by_field_name("declarator") else {
            return;
        };
        let Some(name) = extract_declarator_name(self.k, decl, self.src) else {
            return;
        };
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, &name);
        let tnode = ExtractedNode::new(&type_id, NodeKind::Type, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("c")
            .with_symbol(name.as_str())
            .with_line_range(start, end)
            .with_prop("type_kind", json!("typedef"))
            .with_prop("is_test", json!(self.is_test));
        if self.add_node_once(tnode) {
            self.add_edge_once(self.file_id, &type_id, RelationshipKind::Contains);
        }
    }

    fn handle_function_def(&mut self, node: Node<'_>) {
        let Some(decl) = node.child_by_field_name("declarator") else {
            return;
        };
        let Some(name) = extract_declarator_name(self.k, decl, self.src) else {
            return;
        };
        let (start, end) = line_range(node);
        let fn_id = ids::function_id_with_line(self.file_path, &name, start);
        let is_test = self.is_test || name.starts_with("test_") || name.starts_with("Test");
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name.as_str())
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("c")
            .with_symbol(name.as_str())
            .with_line_range(start, end)
            .with_prop("is_test", json!(is_test));

        if self.add_node_once(fn_node) {
            self.add_edge_once(self.file_id, &fn_id, RelationshipKind::Contains);
        }

        let prev = self.current_fn.replace(fn_id);
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.current_fn = prev;
    }

    fn handle_macro_fn(&mut self, node: Node<'_>) {
        let Some(name_node) = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, self.k.identifier))
        else {
            return;
        };
        let name = node_text_trimmed(name_node, self.src);
        if name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let fn_id = ids::function_id_with_line(self.file_path, name, start);
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("c")
            .with_symbol(name)
            .with_line_range(start, end)
            .with_prop("kind", json!("macro"));
        if self.add_node_once(fn_node) {
            self.add_edge_once(self.file_id, &fn_id, RelationshipKind::Contains);
        }
    }

    fn handle_call(&mut self, node: Node<'_>) {
        let Some(fn_node) = node.child_by_field_name("function") else {
            return;
        };
        let raw = node_text_trimmed(fn_node, self.src);
        let target = raw
            .rsplit("->")
            .next()
            .and_then(|s| s.rsplit('.').next())
            .unwrap_or(raw)
            .trim();
        if target.is_empty() || target.contains('(') || target.contains(' ') {
            return;
        }
        let owner = self.current_fn.as_deref().unwrap_or(self.file_id).to_owned();
        if self.seen_calls.insert((owner.clone(), target.to_owned())) {
            let (line, _) = line_range(node);
            self.pf.add_unresolved(
                UnresolvedRef::new(&owner, target, RelationshipKind::Calls).with_line(line),
            );
        }
    }
}

fn extract_declarator_name(k: &CKinds, node: Node<'_>, src: &str) -> Option<String> {
    let kid = node.kind_id();
    if kid == k.identifier || kid == k.type_identifier || kid == k.field_identifier {
        let s = node_text_trimmed(node, src);
        if !s.is_empty() {
            return Some(s.to_owned());
        }
    }
    if kid == k.function_declarator
        && let Some(inner) = node.child_by_field_name("declarator")
    {
        return extract_declarator_name(k, inner, src);
    }
    if let Some(inner) = node.child_by_field_name("declarator")
        && let Some(n) = extract_declarator_name(k, inner, src)
    {
        return Some(n);
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if let Some(n) = extract_declarator_name(k, child, src) {
            return Some(n);
        }
    }
    None
}
