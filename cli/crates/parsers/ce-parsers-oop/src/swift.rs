//! Tree-sitter Swift parser (`.swift`) powered by `tree-sitter-swift`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `import` dependencies, `class`/`struct`/`enum`/`actor`/`extension`/`protocol` types with
//! inheritance/conformance (`InheritsFrom`), `func`/`init` declarations, outbound HTTP URLs
//! (`URLSession` / `URL(string: "https://...")` -> `ExternalService`), and call expressions.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, emit_external_service_call, extract_file_node, first_child_of_kind_id, ids,
    is_test_file_path, line_range, node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode,
    LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind,
    UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static SWIFT_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_swift::LANGUAGE.into());

define_node_kinds! {
    struct SwiftKinds {
        call_expression => "call_expression",
        class_declaration => "class_declaration",
        function_declaration => "function_declaration",
        identifier => "identifier",
        import_declaration => "import_declaration",
        inheritance_specifier => "inheritance_specifier",
        init_declaration => "init_declaration",
        line_string_literal => "line_string_literal",
        protocol_declaration => "protocol_declaration",
        protocol_function_declaration => "protocol_function_declaration",
        simple_identifier => "simple_identifier",
        type_identifier => "type_identifier",
    }
}

static SWIFT_KINDS: LazyLock<SwiftKinds> =
    LazyLock::new(|| SwiftKinds::from_language(&SWIFT_LANGUAGE));

/// Tree-sitter Swift parser (`.swift`).
pub struct SwiftParser;

impl LanguageParser for SwiftParser {
    fn name(&self) -> &'static str {
        "swift"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["swift"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("tests.swift")
            || lower.ends_with("test.swift")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&SWIFT_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);

        let mut walk = SwiftWalk {
            k: &SWIFT_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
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

struct SwiftWalk<'a, 'b> {
    k: &'static SwiftKinds,
    file_path: &'a str,
    file_id: &'a str,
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

impl<'a, 'b> SwiftWalk<'a, 'b> {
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
            format!("{parent_q}.{name}")
        } else {
            name.to_owned()
        }
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = self.k;
        let kid = node.kind_id();

        if kid == k.import_declaration {
            self.handle_import(node);
            return;
        }
        if kid == k.class_declaration || kid == k.protocol_declaration {
            self.handle_type_decl(node);
            return;
        }
        if kid == k.function_declaration
            || kid == k.protocol_function_declaration
            || kid == k.init_declaration
        {
            self.handle_function(node);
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

    fn handle_import(&mut self, node: Node<'_>) {
        let k = self.k;
        let target = first_child_of_kind_id(node, k.identifier)
            .map(|n| node_text_trimmed(n, self.src))
            .unwrap_or("");
        if !target.is_empty() && self.seen_imports.insert(target.to_owned()) {
            let (line, _) = line_range(node);
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                    .with_line(line),
            );
        }
    }

    fn handle_type_decl(&mut self, node: Node<'_>) {
        let k = self.k;
        let Some(name_node) = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.type_identifier))
            .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
        else {
            return;
        };
        let name = node_text_trimmed(name_node, self.src);
        if name.is_empty() {
            return;
        }
        let qualified = self.qualify(name);
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, &qualified);

        let header = node_text_trimmed(node, self.src);
        let type_kind = if node.kind_id() == k.protocol_declaration {
            "protocol"
        } else if header.contains("struct ") {
            "struct"
        } else if header.contains("enum ") {
            "enum"
        } else if header.contains("actor ") {
            "actor"
        } else if header.contains("extension ") {
            "extension"
        } else {
            "class"
        };

        let tnode = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("swift")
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

        // Inheritance / protocol conformance
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if child.kind_id() == k.inheritance_specifier {
                let base = node_text_trimmed(child, self.src)
                    .split('<')
                    .next()
                    .unwrap_or("")
                    .trim();
                if !base.is_empty() {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                            .with_line(start),
                    );
                }
            }
        }

        self.type_stack.push((type_id, qualified));
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.type_stack.pop();
    }

    fn handle_function(&mut self, node: Node<'_>) {
        let k = self.k;
        let name = if node.kind_id() == k.init_declaration {
            "init"
        } else {
            node.child_by_field_name("name")
                .or_else(|| first_child_of_kind_id(node, k.simple_identifier))
                .map(|n| node_text_trimmed(n, self.src))
                .unwrap_or("")
        };
        if name.is_empty() {
            return;
        }
        let qualified = self.qualify(name);
        let (start, end) = line_range(node);
        let fn_id = ids::function_id_with_line(self.file_path, &qualified, start);
        let is_test = self.is_test || name.starts_with("test");
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("swift")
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
        let k = self.k;
        let Some(callee_node) = node.named_child(0) else {
            return;
        };
        let raw_callee = node_text_trimmed(callee_node, self.src);
        let method = raw_callee.rsplit('.').next().unwrap_or(raw_callee).trim();
        let (line, _) = line_range(node);
        let owner = self
            .current_fn
            .clone()
            .or_else(|| self.type_stack.last().map(|(id, _)| id.clone()))
            .unwrap_or_else(|| self.file_id.to_owned());

        // URL(string: "https://...") / URLSession HTTP calls
        if raw_callee == "URL" || raw_callee.contains("URLSession") || raw_callee.contains("AF.") {
            let mut urls = Vec::new();
            collect_swift_urls(k, node, self.src, &mut urls);
            for url in urls {
                emit_external_service_call(self.pf, self.file_path, &owner, &url, "GET", &url, line);
            }
        }

        if !method.is_empty()
            && !method.contains('(')
            && !method.contains(' ')
            && self.seen_calls.insert((owner.clone(), method.to_owned()))
        {
            self.pf.add_unresolved(
                UnresolvedRef::new(&owner, method, RelationshipKind::Calls).with_line(line),
            );
        }
    }
}

fn collect_swift_urls(k: &SwiftKinds, node: Node<'_>, src: &str, out: &mut Vec<String>) {
    if node.kind_id() == k.line_string_literal {
        let s = node_text_trimmed(node, src).trim_matches('"');
        if s.starts_with("http://") || s.starts_with("https://") {
            out.push(s.to_owned());
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_swift_urls(k, child, src, out);
    }
}
