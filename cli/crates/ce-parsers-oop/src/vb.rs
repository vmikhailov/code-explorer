//! Tree-sitter VB.NET parser (`.vb`) powered by `arborium-vb`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `Imports` dependencies, `Namespace` scopes, `Class`/`Interface`/`Structure`/`Module`/`Enum`
//! types with `Inherits`/`Implements` (`InheritsFrom`), `Sub`/`Function`/`New` methods
//! (`Main` as `EntryPoint`), ASP.NET route attributes (`Endpoint`), `Property` members,
//! and outbound HTTP URLs (`ExternalService`).

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, emit_external_service_call, extract_file_node, first_child_of_kind_id, ids,
    is_test_file_path, line_range, node_text_trimmed, normalize_http_route, parse_tree,
    ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile,
    RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static VB_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_vb::language().into());

define_node_kinds! {
    struct VbKinds {
        attribute => "attribute",
        class_block => "class_block",
        constructor_declaration => "constructor_declaration",
        enum_block => "enum_block",
        identifier => "identifier",
        implements_clause => "implements_clause",
        imports_statement => "imports_statement",
        inherits_clause => "inherits_clause",
        interface_block => "interface_block",
        method_declaration => "method_declaration",
        module_block => "module_block",
        namespace_block => "namespace_block",
        namespace_name => "namespace_name",
        property_declaration => "property_declaration",
        string_literal => "string_literal",
        structure_block => "structure_block",
    }
}

static VB_KINDS: LazyLock<VbKinds> = LazyLock::new(|| VbKinds::from_language(&VB_LANGUAGE));

/// Tree-sitter VB.NET parser (`.vb`).
pub struct VbNetParser;

impl LanguageParser for VbNetParser {
    fn name(&self) -> &'static str {
        "vbnet"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["vb"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("tests.vb")
            || lower.ends_with("test.vb")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&VB_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = VbWalk {
            k: &VB_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            is_test,
            namespace_name: None,
            type_stack: Vec::new(),
            current_fn: None,
            seen_nodes: FxHashSet::default(),
            seen_edges: FxHashSet::default(),
            seen_imports: FxHashSet::default(),
            pf: &mut pf,
        };
        walk.visit(tree.root_node());
        Ok(pf)
    }
}

struct VbWalk<'a, 'b> {
    k: &'static VbKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    namespace_name: Option<String>,
    type_stack: Vec<(String, String)>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    pf: &'b mut ParsedFile,
}

impl VbWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.imports_statement {
            let text = node_text_trimmed(node, self.src);
            let target = text
                .strip_prefix("Imports")
                .or_else(|| text.strip_prefix("imports"))
                .unwrap_or(text)
                .trim();
            if !target.is_empty() && self.seen_imports.insert(target.to_owned()) {
                let line = node.start_position().row as u32 + 1;
                self.pf.add_unresolved(
                    UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
            return;
        }

        if kid == self.k.namespace_block {
            let prev = self.namespace_name.clone();
            if let Some(ns_node) = first_child_of_kind_id(node, self.k.namespace_name)
                .or_else(|| first_child_of_kind_id(node, self.k.identifier))
            {
                let ns = node_text_trimmed(ns_node, self.src);
                if !ns.is_empty() {
                    self.namespace_name = Some(ns.to_owned());
                }
            }
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                self.visit(child);
            }
            self.namespace_name = prev;
            return;
        }

        if kid == self.k.class_block
            || kid == self.k.interface_block
            || kid == self.k.structure_block
            || kid == self.k.module_block
            || kid == self.k.enum_block
        {
            self.extract_type(node);
            return;
        }

        if kid == self.k.method_declaration || kid == self.k.constructor_declaration {
            self.extract_method(node);
            return;
        }

        if kid == self.k.property_declaration {
            self.extract_property(node);
            return;
        }

        if (kid == self.k.inherits_clause || kid == self.k.implements_clause)
            && let Some((_, type_id)) = self.type_stack.last().cloned()
        {
            let line = node.start_position().row as u32 + 1;
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                let raw = node_text_trimmed(child, self.src);
                let base = raw.split('(').next().unwrap_or(raw).trim();
                if !base.is_empty() {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                            .with_line(line),
                    );
                }
            }
            return;
        }

        if kid == self.k.string_literal {
            self.check_http_url_literal(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn extract_type(&mut self, node: Node<'_>) {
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

        let qualified = if let Some((parent, _)) = self.type_stack.last() {
            format!("{parent}.{name}")
        } else if let Some(ref ns) = self.namespace_name {
            format!("{ns}.{name}")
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
        let kid = node.kind_id();
        let type_kind = if kid == self.k.interface_block {
            "interface"
        } else if kid == self.k.structure_block {
            "struct"
        } else if kid == self.k.module_block {
            "module"
        } else if kid == self.k.enum_block {
            "enum"
        } else {
            "class"
        };

        if self.seen_nodes.insert(type_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("vbnet")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("type_kind", json!(type_kind))
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(&owner_id, &type_id, RelationshipKind::Contains);

        // Scan `Inherits ...` / `Implements ...` declarations in the type header lines
        for (idx, raw_line) in node_text_trimmed(node, self.src).lines().enumerate().skip(1) {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('\'') {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            let rest = if lower.starts_with("inherits ") {
                &trimmed["inherits ".len()..]
            } else if lower.starts_with("implements ") {
                &trimmed["implements ".len()..]
            } else {
                break;
            };
            for part in rest.split(',') {
                let base = part.split('(').next().unwrap_or(part).trim();
                if !base.is_empty() {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                            .with_line(sl + idx as u32),
                    );
                }
            }
        }

        self.type_stack.push((qualified, type_id));
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
        self.type_stack.pop();
    }

    fn extract_method(&mut self, node: Node<'_>) {
        let name = if node.kind_id() == self.k.constructor_declaration {
            "New"
        } else {
            let Some(n) = node
                .child_by_field_name("name")
                .or_else(|| first_child_of_kind_id(node, self.k.identifier))
            else {
                return;
            };
            node_text_trimmed(n, self.src)
        };
        if name.is_empty() {
            return;
        }

        let qualified = if let Some((parent, _)) = self.type_stack.last() {
            format!("{parent}.{name}")
        } else {
            name.to_owned()
        };
        let fn_id = ids::function_id(self.file_path, &qualified);
        let (sl, el) = line_range(node);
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
                    .with_language("vbnet")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(&owner_id, &fn_id, RelationshipKind::Contains);

        if name.eq_ignore_ascii_case("main") {
            let ep_id = ids::entrypoint_id(self.project_name, "vbnet", "Main");
            if self.seen_nodes.insert(ep_id.clone()) {
                self.pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "Main")
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("vbnet")
                        .with_line_range(sl, el),
                );
            }
            self.add_edge(&ep_id, &fn_id, RelationshipKind::Calls);
        }

        // Check ASP.NET route attributes (`<HttpGet("/api/...")>`)
        self.scan_route_attrs(node, &fn_id, sl);

        let prev_fn = self.current_fn.replace(fn_id);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
        self.current_fn = prev_fn;
    }

    fn scan_route_attrs(&mut self, node: Node<'_>, fn_id: &str, line: u32) {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind_id() == self.k.attribute {
                let text = node_text_trimmed(child, self.src);
                let lower = text.to_ascii_lowercase();
                let verb = if lower.starts_with("httpget") {
                    "GET"
                } else if lower.starts_with("httppost") {
                    "POST"
                } else if lower.starts_with("httpput") {
                    "PUT"
                } else if lower.starts_with("httpdelete") {
                    "DELETE"
                } else if lower.starts_with("httppatch") {
                    "PATCH"
                } else if lower.starts_with("route") {
                    "ANY"
                } else {
                    continue;
                };
                if let Some(start) = text.find('"')
                    && let Some(end) = text[start + 1..].find('"')
                {
                    let route = &text[start + 1..start + 1 + end];
                    let norm = normalize_http_route("", route);
                    let ep_id = ids::endpoint_id(self.project_name, verb, &norm);
                    if self.seen_nodes.insert(ep_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {norm}"))
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("vbnet")
                                .with_line_range(line, line)
                                .with_prop("http_method", json!(verb))
                                .with_prop("route", json!(norm)),
                        );
                    }
                    self.add_edge(fn_id, &ep_id, RelationshipKind::Exposes);
                }
            } else {
                self.scan_route_attrs(child, fn_id, line);
            }
        }
    }

    fn extract_property(&mut self, node: Node<'_>) {
        let Some((owner_type, owner_id)) = self.type_stack.last().cloned() else {
            return;
        };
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
        let qualified = format!("{owner_type}.{name}");
        let mem_id = ids::member_id(self.file_path, &qualified);
        let (sl, el) = line_range(node);
        if self.seen_nodes.insert(mem_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&mem_id, NodeKind::Member, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("vbnet")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("member_kind", json!("property")),
            );
        }
        self.add_edge(&owner_id, &mem_id, RelationshipKind::Contains);
    }

    fn check_http_url_literal(&mut self, node: Node<'_>) {
        let raw = node_text_trimmed(node, self.src).trim_matches('"');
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
    fn parses_vbnet_classes_inheritance_routes_and_http() {
        let src = r#"
Imports System.Net.Http

Namespace Acme.Legacy
    Public Class OrdersController
        Inherits ControllerBase
        Implements IOrderApi

        Public Property ApiUrl As String

        <HttpGet("/api/legacy/orders")>
        Public Function GetOrders() As String
            Dim url = "https://erp.internal:9000/orders"
            Return url
        End Function
    End Class
End Namespace
"#;
        let ctx = ParseContext::new("Controllers/OrdersController.vb", src);
        let pf = VbNetParser.parse(&ctx).expect("VB.NET parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrdersController"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "ApiUrl"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "GetOrders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /api/legacy/orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "erp.internal:9000"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "System.Net.Http"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "ControllerBase"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "IOrderApi"));
    }
}
