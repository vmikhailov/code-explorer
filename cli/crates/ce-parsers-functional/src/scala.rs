//! Tree-sitter Scala parser (`.scala`, `.sc`) powered by `tree-sitter-scala`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `package` namespaces, `import` dependencies, `class`/`case class`/`trait`/`object`/`enum`
//! types with `extends`/`with` inheritance (`InheritsFrom`), `def` methods/functions,
//! Play/Akka HTTP/Tapir route endpoints, and call expressions.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_test_file_path,
    line_range, node_text_trimmed, normalize_http_route, parse_tree, ExtractedEdge, ExtractedNode,
    LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind,
    UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static SCALA_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_scala::LANGUAGE.into());

define_node_kinds! {
    struct ScalaKinds {
        call_expression => "call_expression",
        class_definition => "class_definition",
        enum_definition => "enum_definition",
        extends_clause => "extends_clause",
        function_declaration => "function_declaration",
        function_definition => "function_definition",
        identifier => "identifier",
        import_declaration => "import_declaration",
        object_definition => "object_definition",
        package_clause => "package_clause",
        package_identifier => "package_identifier",
        string => "string",
        trait_definition => "trait_definition",
        type_identifier => "type_identifier",
    }
}

static SCALA_KINDS: LazyLock<ScalaKinds> =
    LazyLock::new(|| ScalaKinds::from_language(&SCALA_LANGUAGE));

/// Tree-sitter Scala parser (`.scala`, `.sc`).
pub struct ScalaParser;

impl LanguageParser for ScalaParser {
    fn name(&self) -> &'static str {
        "scala"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["scala", "sc"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("spec.scala")
            || lower.ends_with("test.scala")
            || lower.ends_with("suite.scala")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&SCALA_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = ScalaWalk {
            k: &SCALA_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            is_test,
            package_name: None,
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

struct ScalaWalk<'a, 'b> {
    k: &'static ScalaKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    package_name: Option<String>,
    type_stack: Vec<(String, String)>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> ScalaWalk<'a, 'b> {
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
        } else if let Some(pkg) = self.package_name.as_deref() {
            format!("{pkg}.{name}")
        } else {
            name.to_owned()
        }
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = self.k;
        let kid = node.kind_id();

        if kid == k.package_clause {
            if let Some(pkg) = first_child_of_kind_id(node, k.package_identifier) {
                let text = node_text_trimmed(pkg, self.src);
                if !text.is_empty() {
                    self.package_name = Some(text.to_owned());
                }
            }
            if let Some(body) = node.child_by_field_name("body") {
                self.visit(body);
            }
            return;
        }
        if kid == k.import_declaration {
            self.handle_import(node);
            return;
        }
        if kid == k.class_definition
            || kid == k.trait_definition
            || kid == k.object_definition
            || kid == k.enum_definition
        {
            self.handle_type_def(node);
            return;
        }
        if kid == k.function_definition || kid == k.function_declaration {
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
        let raw = node_text_trimmed(node, self.src);
        let stripped = raw.strip_prefix("import ").unwrap_or(raw).trim();
        if !stripped.is_empty() && self.seen_imports.insert(stripped.to_owned()) {
            let (line, _) = line_range(node);
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, stripped, RelationshipKind::DependsOn)
                    .with_line(line),
            );
        }
    }

    fn handle_type_def(&mut self, node: Node<'_>) {
        let k = self.k;
        let Some(name_node) = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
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
        let kid = node.kind_id();
        let type_kind = if kid == k.trait_definition {
            "trait"
        } else if kid == k.object_definition {
            "object"
        } else if kid == k.enum_definition {
            "enum"
        } else if node_text_trimmed(node, self.src).starts_with("case ") {
            "case_class"
        } else {
            "class"
        };

        let tnode = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("scala")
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

        if let Some(ext) = first_child_of_kind_id(node, k.extends_clause) {
            let mut bases = Vec::new();
            collect_scala_type_idents(k, ext, self.src, &mut bases);
            for base in bases {
                self.pf.add_unresolved(
                    UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                        .with_line(start),
                );
            }
        }

        self.type_stack.push((type_id, qualified));
        if let Some(body) = node.child_by_field_name("body") {
            self.visit(body);
        }
        self.type_stack.pop();
    }

    fn handle_function(&mut self, node: Node<'_>) {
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
        let qualified = self.qualify(name);
        let (start, end) = line_range(node);
        let fn_id = ids::function_id_with_line(self.file_path, &qualified, start);
        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("scala")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("is_test", json!(self.is_test));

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
        let Some(fn_node) = node.child_by_field_name("function") else {
            return;
        };
        let raw = node_text_trimmed(fn_node, self.src);
        let method = raw.rsplit('.').next().unwrap_or(raw).trim();
        let (line, _) = line_range(node);
        let owner = self
            .current_fn
            .clone()
            .or_else(|| self.type_stack.last().map(|(id, _)| id.clone()))
            .unwrap_or_else(|| self.file_id.to_owned());

        // Akka HTTP / Tapir path directives: `path("orders")`, `pathPrefix("api")`
        if (method == "path" || method == "pathPrefix")
            && let Some(args) = node.child_by_field_name("arguments")
            && let Some(first_str) = find_first_scala_string(k, args, self.src)
        {
            let route = normalize_http_route("", &first_str);
            let ep_id = ids::endpoint_id(self.project_name, "ANY", &route);
            let ep_node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("ANY {route}"))
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("scala")
                .with_line_range(line, line)
                .with_prop("http_method", json!("ANY"))
                .with_prop("route", json!(route))
                .with_prop("framework", json!("akka-http"));
            if self.add_node_once(ep_node) {
                self.add_edge_once(&owner, &ep_id, RelationshipKind::ExposesEndpoint);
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

fn collect_scala_type_idents(k: &ScalaKinds, node: Node<'_>, src: &str, out: &mut Vec<String>) {
    if node.kind_id() == k.type_identifier {
        let t = node_text_trimmed(node, src);
        if !t.is_empty() {
            out.push(t.to_owned());
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_scala_type_idents(k, child, src, out);
    }
}

fn find_first_scala_string(k: &ScalaKinds, node: Node<'_>, src: &str) -> Option<String> {
    if node.kind_id() == k.string {
        let s = node_text_trimmed(node, src).trim_matches('"');
        if !s.is_empty() {
            return Some(s.to_owned());
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if let Some(found) = find_first_scala_string(k, child, src) {
            return Some(found);
        }
    }
    None
}
