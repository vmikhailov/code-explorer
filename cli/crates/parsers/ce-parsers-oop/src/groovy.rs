//! Tree-sitter Groovy / Gradle / Jenkinsfile parser (`.groovy`, `.gradle`, `.gvy`, `Jenkinsfile`)
//! powered by `arborium-groovy`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `package` declarations, `import` dependencies, `class`/`interface`/`trait`/`enum` types with
//! inheritance (`InheritsFrom`), methods/functions (including Spring/Micronaut/Grails route
//! annotations), outbound HTTP URLs (`ExternalService`), and call expressions.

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

static GROOVY_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_groovy::language().into());

define_node_kinds! {
    struct GroovyKinds {
        annotation => "annotation",
        class_definition => "class_definition",
        dotted_identifier => "dotted_identifier",
        function_call => "function_call",
        function_declaration => "function_declaration",
        function_definition => "function_definition",
        groovy_import => "groovy_import",
        groovy_package => "groovy_package",
        identifier => "identifier",
        juxt_function_call => "juxt_function_call",
        string => "string",
    }
}

static GROOVY_KINDS: LazyLock<GroovyKinds> =
    LazyLock::new(|| GroovyKinds::from_language(&GROOVY_LANGUAGE));

/// Tree-sitter Groovy / Gradle / Jenkinsfile parser.
pub struct GroovyParser;

impl LanguageParser for GroovyParser {
    fn name(&self) -> &'static str {
        "groovy"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["groovy", "gradle", "gvy"]
    }

    fn has_path_matcher(&self) -> bool {
        true
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        let lower = fname.to_ascii_lowercase();
        if lower == "jenkinsfile" || lower.starts_with("jenkinsfile.") {
            return true;
        }
        lower.ends_with(".groovy") || lower.ends_with(".gradle") || lower.ends_with(".gvy")
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("spec.groovy")
            || lower.ends_with("test.groovy")
            || lower.ends_with("tests.groovy")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&GROOVY_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = GroovyWalk {
            k: &GROOVY_KINDS,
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

struct GroovyWalk<'a, 'b> {
    k: &'static GroovyKinds,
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

impl GroovyWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.groovy_package {
            let text = node_text_trimmed(node, self.src);
            let pkg = text
                .strip_prefix("package")
                .unwrap_or(text)
                .trim()
                .trim_end_matches(';');
            if !pkg.is_empty() {
                self.package_name = Some(pkg.to_owned());
            }
            return;
        }

        if kid == self.k.groovy_import {
            self.extract_import(node);
            return;
        }

        if kid == self.k.class_definition {
            self.extract_class(node);
            return;
        }

        if kid == self.k.function_definition || kid == self.k.function_declaration {
            self.extract_function(node);
            return;
        }

        if kid == self.k.function_call || kid == self.k.juxt_function_call {
            self.extract_call(node);
        } else if kid == self.k.string {
            self.check_http_url_literal(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn extract_import(&mut self, node: Node<'_>) {
        let text = node_text_trimmed(node, self.src);
        let after_import = text.strip_prefix("import").unwrap_or(text).trim();
        let target = after_import
            .strip_prefix("static")
            .map_or(after_import, str::trim)
            .trim_end_matches(';');
        let target = target.split(" as ").next().unwrap_or(target).trim();
        if target.is_empty() {
            return;
        }
        let line = node.start_position().row as u32 + 1;
        if self.seen_imports.insert(target.to_owned()) {
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                    .with_line(line),
            );
        }
    }

    fn extract_class(&mut self, node: Node<'_>) {
        let name = node
            .child_by_field_name("name")
            .map(|n| node_text_trimmed(n, self.src))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                first_child_of_kind_id(node, self.k.identifier)
                    .map(|n| node_text_trimmed(n, self.src))
                    .filter(|s| !s.is_empty())
            });
        let Some(name) = name else { return };

        let qualified = if let Some((parent, _)) = self.type_stack.last() {
            format!("{parent}.{name}")
        } else if let Some(ref pkg) = self.package_name {
            format!("{pkg}.{name}")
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

        let header = node_text_trimmed(node, self.src);
        let type_kind = if header.contains("interface ") {
            "interface"
        } else if header.contains("trait ") {
            "trait"
        } else if header.contains("enum ") {
            "enum"
        } else {
            "class"
        };

        if self.seen_nodes.insert(type_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("groovy")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("type_kind", json!(type_kind))
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(&owner_id, &type_id, RelationshipKind::Contains);

        if let Some(first_line) = header.split('{').next() {
            for kw in ["extends", "implements"] {
                if let Some(idx) = first_line.find(kw) {
                    let rest = &first_line[idx + kw.len()..];
                    let clause = rest
                        .split("implements")
                        .next()
                        .unwrap_or(rest)
                        .split("extends")
                        .next()
                        .unwrap_or(rest);
                    for part in clause.split(',') {
                        let base = part.split('<').next().unwrap_or(part).trim();
                        if !base.is_empty() && base != name {
                            self.pf.add_unresolved(
                                UnresolvedRef::new(&type_id, base, RelationshipKind::InheritsFrom)
                                    .with_line(sl),
                            );
                        }
                    }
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

    fn extract_function(&mut self, node: Node<'_>) {
        let name = node
            .child_by_field_name("function")
            .or_else(|| node.child_by_field_name("name"))
            .map(|n| node_text_trimmed(n, self.src))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                first_child_of_kind_id(node, self.k.identifier)
                    .map(|n| node_text_trimmed(n, self.src))
                    .filter(|s| !s.is_empty())
            });
        let Some(name) = name else { return };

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
                    .with_language("groovy")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("is_test", json!(self.is_test || name.starts_with("test"))),
            );
        }
        self.add_edge(&owner_id, &fn_id, RelationshipKind::Contains);

        if name == "main" {
            let ep_id = ids::entrypoint_id(self.project_name, "groovy", "main");
            if self.seen_nodes.insert(ep_id.clone()) {
                self.pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("groovy")
                        .with_line_range(sl, el),
                );
            }
            self.add_edge(&ep_id, &fn_id, RelationshipKind::Calls);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind_id() == self.k.annotation {
                self.check_route_annotation(child, &fn_id, sl);
            }
        }

        let prev_fn = self.current_fn.replace(fn_id);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
        self.current_fn = prev_fn;
    }

    fn check_route_annotation(&mut self, ann: Node<'_>, fn_id: &str, line: u32) {
        let text = node_text_trimmed(ann, self.src);
        let lower = text.to_ascii_lowercase();
        let verb = if lower.contains("@getmapping") || lower.starts_with("@get(") {
            "GET"
        } else if lower.contains("@postmapping") || lower.starts_with("@post(") {
            "POST"
        } else if lower.contains("@putmapping") || lower.starts_with("@put(") {
            "PUT"
        } else if lower.contains("@deletemapping") || lower.starts_with("@delete(") {
            "DELETE"
        } else if lower.contains("@patchmapping") || lower.starts_with("@patch(") {
            "PATCH"
        } else if lower.contains("@requestmapping") {
            "ANY"
        } else {
            return;
        };

        if let Some(route) = extract_quoted_route(text) {
            let norm = normalize_http_route("", route);
            let ep_id = ids::endpoint_id(self.project_name, verb, &norm);
            if self.seen_nodes.insert(ep_id.clone()) {
                self.pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {norm}"))
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("groovy")
                        .with_line_range(line, line)
                        .with_prop("http_method", json!(verb))
                        .with_prop("route", json!(norm)),
                );
            }
            self.add_edge(fn_id, &ep_id, RelationshipKind::Exposes);
        }
    }

    fn extract_call(&mut self, node: Node<'_>) {
        let callee = node
            .child_by_field_name("function")
            .map(|n| node_text_trimmed(n, self.src))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                first_child_of_kind_id(node, self.k.dotted_identifier)
                    .or_else(|| first_child_of_kind_id(node, self.k.identifier))
                    .map(|n| node_text_trimmed(n, self.src))
                    .filter(|s| !s.is_empty())
            });
        let Some(callee) = callee else { return };
        let short = callee.rsplit('.').next().unwrap_or(callee).trim();
        if short.is_empty() || short.len() > 80 {
            return;
        }
        let src_id = self
            .current_fn
            .as_deref()
            .unwrap_or(self.file_id)
            .to_owned();
        let line = node.start_position().row as u32 + 1;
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

fn extract_quoted_route(text: &str) -> Option<&str> {
    for q in ['"', '\''] {
        if let Some(start) = text.find(q)
            && let Some(end) = text[start + 1..].find(q)
        {
            let inner = &text[start + 1..start + 1 + end];
            if inner.starts_with('/') {
                return Some(inner);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_groovy_class_annotations_and_calls() {
        let src = r#"
package com.acme.billing

import com.acme.common.BaseController
import groovy.json.JsonSlurper

class InvoiceController extends BaseController {
    @GetMapping("/api/invoices")
    def listInvoices() {
        def url = "https://ledger.internal:8080/invoices"
        fetchRemote(url)
    }
}
"#;
        let ctx = ParseContext::new("src/main/groovy/InvoiceController.groovy", src);
        let pf = GroovyParser.parse(&ctx).expect("Groovy parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "InvoiceController"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "listInvoices"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /api/invoices"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "ledger.internal:8080"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "com.acme.common.BaseController"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "BaseController"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "fetchRemote"));
        assert!(GroovyParser.matches_path("Jenkinsfile"));
    }
}
