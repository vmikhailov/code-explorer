//! Tree-sitter C++ parser (`.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx`, `.inl`)
//! powered by `tree-sitter-cpp`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `#include` dependencies, `namespace` scopes, `class`/`struct`/`union`/`enum` types with
//! `base_class_clause` inheritance (`InheritsFrom`), functions/methods (including out-of-line
//! `Class::method` definitions), and call expressions.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_test_file_path,
    line_range, node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser,
    NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static CPP_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_cpp::LANGUAGE.into());

define_node_kinds! {
    struct CppKinds {
        base_class_clause => "base_class_clause",
        call_expression => "call_expression",
        class_specifier => "class_specifier",
        destructor_name => "destructor_name",
        enum_specifier => "enum_specifier",
        field_identifier => "field_identifier",
        function_declarator => "function_declarator",
        function_definition => "function_definition",
        identifier => "identifier",
        namespace_definition => "namespace_definition",
        namespace_identifier => "namespace_identifier",
        nested_namespace_specifier => "nested_namespace_specifier",
        preproc_include => "preproc_include",
        qualified_identifier => "qualified_identifier",
        string_literal => "string_literal",
        struct_specifier => "struct_specifier",
        system_lib_string => "system_lib_string",
        type_identifier => "type_identifier",
        union_specifier => "union_specifier",
    }
}

static CPP_KINDS: LazyLock<CppKinds> = LazyLock::new(|| CppKinds::from_language(&CPP_LANGUAGE));

/// Tree-sitter C++ parser (`.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx`, `.inl`).
pub struct CppParser;

impl LanguageParser for CppParser {
    fn name(&self) -> &'static str {
        "cpp"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["cpp", "cc", "cxx", "hpp", "hh", "hxx", "inl"]
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&CPP_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = is_test_file_path(ctx.file_path);

        let mut walk = CppWalk {
            k: &CPP_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            is_test,
            ns_stack: Vec::new(),
            type_stack: Vec::new(),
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

struct CppWalk<'a, 'b> {
    k: &'static CppKinds,
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    is_test: bool,
    ns_stack: Vec<String>,
    type_stack: Vec<(String, String)>, // (type_id, qualified_name)
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_includes: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> CppWalk<'a, 'b> {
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

    fn qualify(&self, name: &str) -> String {
        if let Some((_, parent_q)) = self.type_stack.last() {
            return format!("{parent_q}::{name}");
        }
        if !self.ns_stack.is_empty() {
            return format!("{}::{name}", self.ns_stack.join("::"));
        }
        name.to_owned()
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = self.k;
        let kid = node.kind_id();

        if kid == k.preproc_include {
            self.handle_include(node);
            return;
        }
        if kid == k.namespace_definition {
            self.handle_namespace(node);
            return;
        }
        if kid == k.class_specifier
            || kid == k.struct_specifier
            || kid == k.union_specifier
            || kid == k.enum_specifier
        {
            self.handle_type_spec(node);
            return;
        }
        if kid == k.function_definition {
            self.handle_function_def(node);
            return;
        }
        if kid == k.call_expression {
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

    fn handle_namespace(&mut self, node: Node<'_>) {
        let k = self.k;
        let ns_name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.namespace_identifier))
            .or_else(|| first_child_of_kind_id(node, k.nested_namespace_specifier))
            .map(|n| node_text_trimmed(n, self.src).to_owned())
            .filter(|s| !s.is_empty());

        if let Some(ref ns) = ns_name {
            self.ns_stack.push(ns.clone());
        }
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        if ns_name.is_some() {
            self.ns_stack.pop();
        }
    }

    fn handle_type_spec(&mut self, node: Node<'_>) {
        let k = self.k;
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        let Some(name_node) = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.type_identifier))
        else {
            self.visit(body);
            return;
        };
        let name = node_text_trimmed(name_node, self.src);
        if name.is_empty() {
            self.visit(body);
            return;
        }
        let qualified = self.qualify(name);
        let kid = node.kind_id();
        let type_kind = if kid == k.class_specifier {
            "class"
        } else if kid == k.union_specifier {
            "union"
        } else if kid == k.enum_specifier {
            "enum"
        } else {
            "struct"
        };
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, &qualified);
        let tnode = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("cpp")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("type_kind", json!(type_kind))
            .with_prop("is_test", json!(self.is_test));

        if self.add_node_once(tnode) {
            let owner = self
                .type_stack
                .last()
                .map(|(id, _)| id.as_str())
                .unwrap_or(self.file_id)
                .to_owned();
            self.add_edge_once(&owner, &type_id, RelationshipKind::Contains);
        }

        // Base classes (`: public BaseA, virtual BaseB`)
        if let Some(bases) = first_child_of_kind_id(node, k.base_class_clause) {
            let mut base_names = Vec::new();
            collect_base_types(k, bases, self.src, &mut base_names);
            for base in base_names {
                self.pf.add_unresolved(
                    UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                        .with_line(start),
                );
            }
        }

        self.type_stack.push((type_id, qualified));
        self.visit(body);
        self.type_stack.pop();
    }

    fn handle_function_def(&mut self, node: Node<'_>) {
        let Some(decl) = node.child_by_field_name("declarator") else {
            return;
        };
        let Some(raw_name) = extract_cpp_declarator_name(self.k, decl, self.src) else {
            return;
        };
        let short_name = raw_name.rsplit("::").next().unwrap_or(&raw_name);
        let qualified = if raw_name.contains("::") {
            if !self.ns_stack.is_empty() && !raw_name.starts_with("::") {
                format!("{}::{raw_name}", self.ns_stack.join("::"))
            } else {
                raw_name.clone()
            }
        } else {
            self.qualify(&raw_name)
        };

        let (start, end) = line_range(node);
        let fn_id = ids::function_id_with_line(self.file_path, &qualified, start);
        let is_test = self.is_test || short_name.starts_with("Test") || short_name.starts_with("test_");
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, short_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("cpp")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("is_test", json!(is_test));

        if self.add_node_once(fn_node) {
            if let Some((type_id, _)) = self.type_stack.last() {
                let owner = type_id.clone();
                self.add_edge_once(&owner, &fn_id, RelationshipKind::HasMethod);
            } else {
                self.add_edge_once(self.file_id, &fn_id, RelationshipKind::Contains);
            }
        }

        let prev = self.current_fn.replace(fn_id);
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.current_fn = prev;
    }

    fn handle_call(&mut self, node: Node<'_>) {
        let Some(fn_node) = node.child_by_field_name("function") else {
            return;
        };
        let raw = node_text_trimmed(fn_node, self.src);
        let clean = raw
            .rsplit("->")
            .next()
            .and_then(|s| s.rsplit('.').next())
            .unwrap_or(raw)
            .split('<')
            .next()
            .unwrap_or(raw)
            .trim();
        if clean.is_empty() || clean.contains('(') || clean.contains(' ') {
            return;
        }
        let owner = self.current_fn.as_deref().unwrap_or(self.file_id).to_owned();
        if self.seen_calls.insert((owner.clone(), clean.to_owned())) {
            let (line, _) = line_range(node);
            self.pf.add_unresolved(
                UnresolvedRef::new(&owner, clean, RelationshipKind::Calls).with_line(line),
            );
        }
    }
}

fn collect_base_types(k: &CppKinds, node: Node<'_>, src: &str, out: &mut Vec<String>) {
    let kid = node.kind_id();
    if kid == k.type_identifier || kid == k.qualified_identifier {
        let text = node_text_trimmed(node, src)
            .split('<')
            .next()
            .unwrap_or("")
            .trim();
        if !text.is_empty() {
            out.push(text.to_owned());
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_base_types(k, child, src, out);
    }
}

fn extract_cpp_declarator_name(k: &CppKinds, node: Node<'_>, src: &str) -> Option<String> {
    let kid = node.kind_id();
    if kid == k.qualified_identifier
        || kid == k.identifier
        || kid == k.field_identifier
        || kid == k.destructor_name
    {
        let s = node_text_trimmed(node, src);
        if !s.is_empty() {
            return Some(s.to_owned());
        }
    }
    if kid == k.function_declarator
        && let Some(inner) = node.child_by_field_name("declarator")
    {
        return extract_cpp_declarator_name(k, inner, src);
    }
    if let Some(inner) = node.child_by_field_name("declarator")
        && let Some(n) = extract_cpp_declarator_name(k, inner, src)
    {
        return Some(n);
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if let Some(n) = extract_cpp_declarator_name(k, child, src) {
            return Some(n);
        }
    }
    None
}
