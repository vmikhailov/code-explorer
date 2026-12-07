//! Tree-sitter Objective-C / Objective-C++ parser (`.m`, `.mm`) powered by `arborium-objc`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `#import`/`#include`/`@import` dependencies, `@interface`/`@implementation`/`@protocol`
//! classes with superclass & protocol conformance (`InheritsFrom`), Objective-C methods and C
//! functions, `@property` members, message sends (`[target selector:]`) and C calls, and
//! outbound HTTP URLs (`ExternalService`).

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

static OBJC_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_objc::language().into());

define_node_kinds! {
    struct ObjcKinds {
        call_expression => "call_expression",
        class_implementation => "class_implementation",
        class_interface => "class_interface",
        function_declarator => "function_declarator",
        function_definition => "function_definition",
        identifier => "identifier",
        message_expression => "message_expression",
        method_declaration => "method_declaration",
        method_definition => "method_definition",
        method_parameter => "method_parameter",
        module_import => "module_import",
        preproc_include => "preproc_include",
        property_declaration => "property_declaration",
        protocol_declaration => "protocol_declaration",
        protocol_reference_list => "protocol_reference_list",
        string_literal => "string_literal",
        system_lib_string => "system_lib_string",
        type_identifier => "type_identifier",
    }
}

static OBJC_KINDS: LazyLock<ObjcKinds> =
    LazyLock::new(|| ObjcKinds::from_language(&OBJC_LANGUAGE));

/// Tree-sitter Objective-C / Objective-C++ parser (`.m`, `.mm`).
pub struct ObjcParser;

impl LanguageParser for ObjcParser {
    fn name(&self) -> &'static str {
        "objc"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["m", "mm"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("tests.m")
            || lower.ends_with("test.m")
            || lower.ends_with("tests.mm")
            || lower.ends_with("test.mm")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&OBJC_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = ObjcWalk {
            k: &OBJC_KINDS,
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

struct ObjcWalk<'a, 'b> {
    k: &'static ObjcKinds,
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

impl ObjcWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.preproc_include || kid == self.k.module_import {
            self.extract_import(node);
            return;
        }

        if kid == self.k.class_interface
            || kid == self.k.class_implementation
            || kid == self.k.protocol_declaration
        {
            self.extract_objc_type(node);
            return;
        }

        if kid == self.k.method_definition || kid == self.k.method_declaration {
            self.extract_objc_method(node);
            return;
        }

        if kid == self.k.function_definition {
            self.extract_c_function(node);
            return;
        }

        if kid == self.k.property_declaration {
            self.extract_property(node);
            return;
        }

        if kid == self.k.message_expression {
            self.extract_message_send(node);
        } else if kid == self.k.call_expression {
            self.extract_c_call(node);
        } else if kid == self.k.string_literal {
            self.check_http_url_literal(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn extract_import(&mut self, node: Node<'_>) {
        let target = if node.kind_id() == self.k.preproc_include {
            first_child_of_kind_id(node, self.k.system_lib_string)
                .or_else(|| first_child_of_kind_id(node, self.k.string_literal))
                .map(|n| {
                    node_text_trimmed(n, self.src)
                        .trim_matches(|c| matches!(c, '"' | '<' | '>'))
                        .to_owned()
                })
        } else {
            let text = node_text_trimmed(node, self.src);
            let cleaned = text
                .strip_prefix("@import")
                .unwrap_or(text)
                .trim()
                .trim_end_matches(';');
            (!cleaned.is_empty()).then(|| cleaned.to_owned())
        };

        let Some(target) = target.filter(|s| !s.is_empty()) else {
            return;
        };
        let line = node.start_position().row as u32 + 1;
        if self.seen_imports.insert(target.clone()) {
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                    .with_line(line),
            );
        }
    }

    fn extract_objc_type(&mut self, node: Node<'_>) {
        let mut idents: Vec<&str> = Vec::new();
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind_id() == self.k.identifier || child.kind_id() == self.k.type_identifier {
                let t = node_text_trimmed(child, self.src);
                if !t.is_empty() {
                    idents.push(t);
                }
            }
        }
        let Some(&name) = idents.first() else { return };

        let type_id = ids::type_id(self.file_path, name);
        let (sl, el) = line_range(node);
        let type_kind = match node.kind_id() {
            x if x == self.k.protocol_declaration => "protocol",
            x if x == self.k.class_implementation => "implementation",
            _ => "interface",
        };

        if self.seen_nodes.insert(type_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("objc")
                    .with_symbol(name)
                    .with_line_range(sl, el)
                    .with_prop("type_kind", json!(type_kind))
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(self.file_id, &type_id, RelationshipKind::Contains);

        if let Some(superclass) = node
            .child_by_field_name("superclass")
            .map(|n| node_text_trimmed(n, self.src))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let text = node_text_trimmed(node, self.src);
                if text.lines().next().is_some_and(|l| l.contains(':')) {
                    idents.get(1).copied()
                } else {
                    None
                }
            })
        {
            self.pf.add_unresolved(
                UnresolvedRef::new(&type_id, superclass, RelationshipKind::InheritsFrom)
                    .with_line(sl),
            );
        }

        if let Some(proto_list) = find_descendant_by_kid(node, self.k.protocol_reference_list) {
            let mut pc = proto_list.walk();
            for p in proto_list.children(&mut pc) {
                if p.kind_id() == self.k.identifier || p.kind_id() == self.k.type_identifier {
                    let pname = node_text_trimmed(p, self.src);
                    if !pname.is_empty() {
                        self.pf.add_unresolved(
                            UnresolvedRef::new(&type_id, pname, RelationshipKind::InheritsFrom)
                                .with_line(sl),
                        );
                    }
                }
            }
        } else if let Some(first_line) = node_text_trimmed(node, self.src).lines().next()
            && let Some(lt) = first_line.find('<')
            && let Some(gt) = first_line[lt + 1..].find('>')
        {
            for pname in first_line[lt + 1..lt + 1 + gt].split(',') {
                let pname = pname.trim();
                if !pname.is_empty() {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&type_id, pname, RelationshipKind::InheritsFrom)
                            .with_line(sl),
                    );
                }
            }
        }

        self.type_stack.push((name.to_owned(), type_id));
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
        self.type_stack.pop();
    }

    fn extract_objc_method(&mut self, node: Node<'_>) {
        let mut selector = String::new();
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            let ckid = child.kind_id();
            if ckid == self.k.identifier {
                let t = node_text_trimmed(child, self.src);
                if !t.is_empty() {
                    selector.push_str(t);
                }
            } else if ckid == self.k.method_parameter {
                if let Some(id) = first_child_of_kind_id(child, self.k.identifier) {
                    let t = node_text_trimmed(id, self.src);
                    if !t.is_empty() {
                        selector.push_str(t);
                        selector.push(':');
                    }
                } else {
                    selector.push(':');
                }
            }
        }
        if selector.is_empty() {
            return;
        }

        let qualified = if let Some((parent, _)) = self.type_stack.last() {
            format!("{parent}.{selector}")
        } else {
            selector.clone()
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
                ExtractedNode::new(&fn_id, NodeKind::Function, &selector)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("objc")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop(
                        "is_test",
                        json!(self.is_test || selector.starts_with("test")),
                    ),
            );
        }
        self.add_edge(&owner_id, &fn_id, RelationshipKind::Contains);

        let prev_fn = self.current_fn.replace(fn_id);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
        self.current_fn = prev_fn;
    }

    fn extract_c_function(&mut self, node: Node<'_>) {
        let Some(decl) = find_descendant_by_kid(node, self.k.function_declarator) else {
            return;
        };
        let Some(id_node) = first_child_of_kind_id(decl, self.k.identifier) else {
            return;
        };
        let name = node_text_trimmed(id_node, self.src);
        if name.is_empty() {
            return;
        }

        let fn_id = ids::function_id(self.file_path, name);
        let (sl, el) = line_range(node);
        if self.seen_nodes.insert(fn_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&fn_id, NodeKind::Function, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("objc")
                    .with_symbol(name)
                    .with_line_range(sl, el)
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(self.file_id, &fn_id, RelationshipKind::Contains);

        if name == "main" {
            let ep_id = ids::entrypoint_id(self.project_name, "objc", "main");
            if self.seen_nodes.insert(ep_id.clone()) {
                self.pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("objc")
                        .with_line_range(sl, el),
                );
            }
            self.add_edge(&ep_id, &fn_id, RelationshipKind::Calls);
        }

        let prev_fn = self.current_fn.replace(fn_id);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
        self.current_fn = prev_fn;
    }

    fn extract_property(&mut self, node: Node<'_>) {
        let Some((owner_type, owner_id)) = self.type_stack.last().cloned() else {
            return;
        };
        let mut prop_name: Option<&str> = None;
        collect_last_identifier(node, self.k.identifier, self.src, &mut prop_name);
        let Some(name) = prop_name else { return };

        let qualified = format!("{owner_type}.{name}");
        let mem_id = ids::member_id(self.file_path, &qualified);
        let (sl, el) = line_range(node);
        if self.seen_nodes.insert(mem_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&mem_id, NodeKind::Member, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("objc")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("member_kind", json!("property")),
            );
        }
        self.add_edge(&owner_id, &mem_id, RelationshipKind::Contains);
    }

    fn extract_message_send(&mut self, node: Node<'_>) {
        let selector = node
            .child_by_field_name("method")
            .map(|n| node_text_trimmed(n, self.src))
            .filter(|s| !s.is_empty());
        let Some(sel) = selector else { return };
        let short = sel.trim();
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

    fn extract_c_call(&mut self, node: Node<'_>) {
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        let name = node_text_trimmed(func, self.src);
        let short = name.rsplit(['.', '>']).next().unwrap_or(name).trim();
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
        let raw = node_text_trimmed(node, self.src)
            .trim_start_matches('@')
            .trim_matches('"');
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

fn collect_last_identifier<'a>(node: Node<'a>, id_kid: u16, src: &'a str, out: &mut Option<&'a str>) {
    if node.kind_id() == id_kid {
        let t = node_text_trimmed(node, src);
        if !t.is_empty() {
            *out = Some(t);
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_last_identifier(child, id_kid, src, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_objc_interface_implementation_and_http() {
        let src = r#"
#import <Foundation/Foundation.h>
@import UIKit;

@protocol SyncDelegate <NSObject>
- (void)didFinishSync;
@end

@interface OrdersClient : NSObject <SyncDelegate>
@property (nonatomic, copy) NSString *baseUrl;
- (void)fetchOrders;
@end

@implementation OrdersClient
- (void)fetchOrders {
    NSURL *url = [NSURL URLWithString:@"https://api.orders.internal/v1/items"];
    [self didFinishSync];
}
@end
"#;
        let ctx = ParseContext::new("Sources/OrdersClient.m", src);
        let pf = ObjcParser.parse(&ctx).expect("ObjC parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "SyncDelegate"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrdersClient"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "baseUrl"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "fetchOrders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "api.orders.internal"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Foundation/Foundation.h"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "UIKit"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "NSObject"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "SyncDelegate"));
    }
}
