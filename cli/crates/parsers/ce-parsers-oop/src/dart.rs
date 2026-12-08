//! Tree-sitter Dart / Flutter parser (`.dart`) powered by `arborium-dart`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `import`/`export`/`part` directives, `class`/`mixin`/`enum`/`extension`/`typedef` types with
//! `extends`/`implements`/`with` inheritance (`InheritsFrom`), functions/methods/constructors
//! (including `main()` as `EntryPoint`), HTTP route registrations (`shelf_router` / `GoRoute`),
//! outbound HTTP URLs (`ExternalService`), and call expressions.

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

static DART_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_dart::language().into());

define_node_kinds! {
    struct DartKinds {
        argument_part => "argument_part",
        class_definition => "class_definition",
        constant_constructor_signature => "constant_constructor_signature",
        constructor_invocation => "constructor_invocation",
        constructor_signature => "constructor_signature",
        enum_declaration => "enum_declaration",
        extension_declaration => "extension_declaration",
        extension_type_declaration => "extension_type_declaration",
        factory_constructor_signature => "factory_constructor_signature",
        function_signature => "function_signature",
        getter_signature => "getter_signature",
        identifier => "identifier",
        import_or_export => "import_or_export",
        interfaces => "interfaces",
        method_signature => "method_signature",
        mixin_declaration => "mixin_declaration",
        mixins => "mixins",
        part_directive => "part_directive",
        selector => "selector",
        setter_signature => "setter_signature",
        string_literal => "string_literal",
        superclass => "superclass",
        type_alias => "type_alias",
        type_identifier => "type_identifier",
    }
}

static DART_KINDS: LazyLock<DartKinds> =
    LazyLock::new(|| DartKinds::from_language(&DART_LANGUAGE));

/// Tree-sitter Dart / Flutter parser (`.dart`).
pub struct DartParser;

impl LanguageParser for DartParser {
    fn name(&self) -> &'static str {
        "dart"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["dart"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.dart") || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&DART_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = DartWalk {
            k: &DART_KINDS,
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

struct DartWalk<'a, 'b> {
    k: &'static DartKinds,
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

impl DartWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.import_or_export || kid == self.k.part_directive {
            self.extract_import(node);
            return;
        }

        if kid == self.k.class_definition
            || kid == self.k.mixin_declaration
            || kid == self.k.enum_declaration
            || kid == self.k.extension_declaration
            || kid == self.k.extension_type_declaration
            || kid == self.k.type_alias
        {
            self.extract_type(node);
            return;
        }

        if kid == self.k.method_signature
            || kid == self.k.function_signature
            || kid == self.k.constructor_signature
            || kid == self.k.factory_constructor_signature
            || kid == self.k.constant_constructor_signature
        {
            self.extract_function(node);
            return;
        }

        if kid == self.k.selector || kid == self.k.constructor_invocation {
            self.extract_call_like(node);
        } else if kid == self.k.string_literal {
            self.check_http_url_literal(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn extract_import(&mut self, node: Node<'_>) {
        let mut target = None;
        find_first_string(node, self.k.string_literal, self.src, &mut target);
        let Some(raw) = target else { return };
        let cleaned = strip_dart_quotes(&raw);
        if cleaned.is_empty() {
            return;
        }
        let line = node.start_position().row as u32 + 1;
        if self.seen_imports.insert(cleaned.to_owned()) {
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, cleaned, RelationshipKind::DependsOn)
                    .with_line(line),
            );
        }
    }

    fn extract_type(&mut self, node: Node<'_>) {
        let name = node
            .child_by_field_name("name")
            .and_then(|n| {
                let t = node_text_trimmed(n, self.src);
                (!t.is_empty()).then_some(t)
            })
            .or_else(|| {
                first_child_of_kind_id(node, self.k.identifier)
                    .map(|n| node_text_trimmed(n, self.src))
                    .filter(|s| !s.is_empty())
            });
        let Some(name) = name else { return };

        let qualified = if let Some((parent_name, _)) = self.type_stack.last() {
            format!("{parent_name}.{name}")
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

        let type_kind = match node.kind_id() {
            x if x == self.k.mixin_declaration => "mixin",
            x if x == self.k.enum_declaration => "enum",
            x if x == self.k.extension_declaration => "extension",
            x if x == self.k.extension_type_declaration => "extension_type",
            x if x == self.k.type_alias => "typedef",
            _ => "class",
        };

        if self.seen_nodes.insert(type_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("dart")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("type_kind", json!(type_kind))
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(&owner_id, &type_id, RelationshipKind::Contains);

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            let ckid = child.kind_id();
            if ckid == self.k.superclass || ckid == self.k.interfaces || ckid == self.k.mixins {
                self.collect_base_types(child, &type_id, sl);
            }
        }

        self.type_stack.push((qualified, type_id));
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            let ckid = child.kind_id();
            if ckid != self.k.superclass && ckid != self.k.interfaces && ckid != self.k.mixins {
                self.visit(child);
            }
        }
        self.type_stack.pop();
    }

    fn collect_base_types(&mut self, clause: Node<'_>, type_id: &str, line: u32) {
        let mut cursor = clause.walk();
        for child in clause.children(&mut cursor) {
            if child.kind_id() == self.k.type_identifier {
                let base = node_text_trimmed(child, self.src);
                if !base.is_empty() {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(type_id, base, RelationshipKind::InheritsFrom)
                            .with_line(line),
                    );
                }
            } else {
                self.collect_base_types(child, type_id, line);
            }
        }
    }

    fn extract_function(&mut self, sig_node: Node<'_>) {
        if sig_node.kind_id() == self.k.function_signature
            && sig_node
                .parent()
                .is_some_and(|p| p.kind_id() == self.k.method_signature)
        {
            return;
        }

        let Some(name) = extract_dart_callable_name(sig_node, self.k, self.src) else {
            return;
        };

        let qualified = if let Some((parent, _)) = self.type_stack.last() {
            format!("{parent}.{name}")
        } else {
            name.clone()
        };
        let fn_id = ids::function_id(self.file_path, &qualified);
        let owner_id = self
            .type_stack
            .last()
            .map_or(self.file_id, |(_, id)| id.as_str())
            .to_owned();

        let body_node = sig_node.next_named_sibling();
        let (sl, mut el) = line_range(sig_node);
        if let Some(b) = body_node {
            el = el.max(b.end_position().row as u32 + 1);
        }

        if self.seen_nodes.insert(fn_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&fn_id, NodeKind::Function, &name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("dart")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("is_test", json!(self.is_test || name.starts_with("test"))),
            );
        }
        self.add_edge(&owner_id, &fn_id, RelationshipKind::Contains);

        if self.type_stack.is_empty() && name == "main" {
            let ep_id = ids::entrypoint_id(self.project_name, "dart", "main");
            if self.seen_nodes.insert(ep_id.clone()) {
                self.pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("dart")
                        .with_line_range(sl, el),
                );
            }
            self.add_edge(&ep_id, &fn_id, RelationshipKind::Calls);
        }

        let prev_fn = self.current_fn.replace(fn_id);
        if let Some(body) = body_node {
            self.visit(body);
        }
        self.current_fn = prev_fn;
    }

    fn extract_call_like(&mut self, node: Node<'_>) {
        let src_id = self
            .current_fn
            .as_deref()
            .unwrap_or(self.file_id)
            .to_owned();
        let line = node.start_position().row as u32 + 1;

        if node.kind_id() == self.k.selector {
            let Some(next) = node.next_named_sibling() else {
                return;
            };
            if next.kind_id() != self.k.selector
                || first_child_of_kind_id(next, self.k.argument_part).is_none()
            {
                return;
            }
            let raw = node_text_trimmed(node, self.src);
            let method = raw.trim_start_matches(['.', '?', '!']).trim();
            if method.is_empty() || method.len() > 80 {
                return;
            }

            if self.seen_calls.insert((src_id.clone(), method.to_owned())) {
                self.pf.add_unresolved(
                    UnresolvedRef::new(&src_id, method, RelationshipKind::Calls).with_line(line),
                );
            }

            let lower_m = method.to_ascii_lowercase();
            if matches!(
                lower_m.as_str(),
                "get" | "post" | "put" | "delete" | "patch" | "head" | "options" | "all"
            ) {
                let mut first_str = None;
                find_first_string(next, self.k.string_literal, self.src, &mut first_str);
                if let Some(s) = first_str {
                    let route = strip_dart_quotes(&s);
                    if route.starts_with('/') && !route.starts_with("//") {
                        let norm = normalize_http_route("", route);
                        let verb = lower_m.to_ascii_uppercase();
                        let ep_id = ids::endpoint_id(self.project_name, &verb, &norm);
                        if self.seen_nodes.insert(ep_id.clone()) {
                            self.pf.add_node(
                                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {norm}"))
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language("dart")
                                    .with_line_range(line, line)
                                    .with_prop("http_method", json!(verb))
                                    .with_prop("route", json!(norm)),
                            );
                        }
                        self.add_edge(&src_id, &ep_id, RelationshipKind::Exposes);
                    }
                }
            }
        } else if node.kind_id() == self.k.constructor_invocation {
            let text = node_text_trimmed(node, self.src);
            if let Some(callee) = text.split('(').next().map(str::trim)
                && !callee.is_empty()
                && callee.len() <= 80
                && self.seen_calls.insert((src_id.clone(), callee.to_owned()))
            {
                self.pf.add_unresolved(
                    UnresolvedRef::new(&src_id, callee, RelationshipKind::Calls).with_line(line),
                );
            }
        }
    }

    fn check_http_url_literal(&mut self, node: Node<'_>) {
        let raw = strip_dart_quotes(node_text_trimmed(node, self.src));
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

fn extract_dart_callable_name(node: Node<'_>, k: &DartKinds, src: &str) -> Option<String> {
    if let Some(n) = node.child_by_field_name("name") {
        let t = node_text_trimmed(n, src);
        if !t.is_empty() {
            return Some(t.to_owned());
        }
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let ckid = child.kind_id();
        if ckid == k.identifier {
            let t = node_text_trimmed(child, src);
            if !t.is_empty() {
                return Some(t.to_owned());
            }
        }
        if (ckid == k.function_signature
            || ckid == k.constructor_signature
            || ckid == k.factory_constructor_signature
            || ckid == k.constant_constructor_signature
            || ckid == k.getter_signature
            || ckid == k.setter_signature)
            && let Some(inner) = extract_dart_callable_name(child, k, src)
        {
            return Some(inner);
        }
    }
    None
}

fn find_first_string(node: Node<'_>, string_kid: u16, src: &str, out: &mut Option<String>) {
    if out.is_some() {
        return;
    }
    if node.kind_id() == string_kid {
        let t = node_text_trimmed(node, src);
        if !t.is_empty() {
            *out = Some(t.to_owned());
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        find_first_string(child, string_kid, src, out);
        if out.is_some() {
            return;
        }
    }
}

fn strip_dart_quotes(s: &str) -> &str {
    let s = s.trim();
    let s = s.strip_prefix('r').unwrap_or(s);
    if let Some(inner) = s.strip_prefix("'''").and_then(|x| x.strip_suffix("'''")) {
        return inner;
    }
    if let Some(inner) = s.strip_prefix("\"\"\"").and_then(|x| x.strip_suffix("\"\"\"")) {
        return inner;
    }
    s.trim_matches(|c| c == '\'' || c == '"')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dart_flutter_classes_routes_and_http() {
        let src = r#"
import 'package:flutter/material.dart';
import 'package:shelf_router/shelf_router.dart';
import 'package:http/http.dart' as http;

abstract class BaseService {}

mixin LoggingMixin {}

class OrdersController extends BaseService with LoggingMixin {
  Future<void> fetchOrders() async {
    await http.get(Uri.parse('https://orders.internal:8443/v1/list'));
  }

  Router get router {
    final r = Router();
    r.get('/api/orders', fetchOrders);
    return r;
  }
}

void main() {
  final ctrl = OrdersController();
  ctrl.fetchOrders();
}
"#;
        let ctx = ParseContext::new("lib/orders_controller.dart", src);
        let pf = DartParser.parse(&ctx).expect("Dart parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrdersController"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "LoggingMixin"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "fetchOrders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint && n.name == "main"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /api/orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "orders.internal:8443"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "package:flutter/material.dart"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "BaseService"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "LoggingMixin"));
    }
}
