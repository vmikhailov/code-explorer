//! Tree-sitter F# parser (`.fs`, `.fsi`, `.fsx`) powered by `arborium-fsharp`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `namespace`/`module` scopes, `open` dependencies, `type` definitions (records, discriminated
//! unions, classes, interfaces, enums, abbreviations) with inheritance (`InheritsFrom`),
//! `let` functions and `member` methods (`[<EntryPoint>]` / `main` as `EntryPoint`),
//! Giraffe/Saturn HTTP routes (`Endpoint`), and outbound HTTP URLs (`ExternalService`).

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

static FSHARP_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_fsharp::language().into());

define_node_kinds! {
    struct FSharpKinds {
        application_expression => "application_expression",
        class_inherits_decl => "class_inherits_decl",
        enum_type_defn => "enum_type_defn",
        function_declaration_left => "function_declaration_left",
        function_or_value_defn => "function_or_value_defn",
        identifier => "identifier",
        import_decl => "import_decl",
        interface_implementation => "interface_implementation",
        interface_type_defn => "interface_type_defn",
        long_identifier => "long_identifier",
        long_identifier_or_op => "long_identifier_or_op",
        member_defn => "member_defn",
        method_or_prop_defn => "method_or_prop_defn",
        module_defn => "module_defn",
        named_module => "named_module",
        namespace => "namespace",
        record_type_defn => "record_type_defn",
        string => "string",
        type_abbrev_defn => "type_abbrev_defn",
        type_definition => "type_definition",
        type_name => "type_name",
        union_type_defn => "union_type_defn",
    }
}

static FSHARP_KINDS: LazyLock<FSharpKinds> =
    LazyLock::new(|| FSharpKinds::from_language(&FSHARP_LANGUAGE));

/// Tree-sitter F# parser (`.fs`, `.fsi`, `.fsx`).
pub struct FSharpParser;

impl LanguageParser for FSharpParser {
    fn name(&self) -> &'static str {
        "fsharp"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["fs", "fsi", "fsx"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("tests.fs")
            || lower.ends_with("test.fs")
            || lower.ends_with("spec.fs")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&FSHARP_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = FSharpWalk {
            k: &FSHARP_KINDS,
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
            seen_calls: FxHashSet::default(),
            pf: &mut pf,
        };

        walk.visit(tree.root_node());
        Ok(pf)
    }
}

struct FSharpWalk<'a, 'b> {
    k: &'static FSharpKinds,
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
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl FSharpWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.namespace {
            if let Some(id) = first_child_of_kind_id(node, self.k.long_identifier) {
                let ns = node_text_trimmed(id, self.src);
                if !ns.is_empty() {
                    self.namespace_name = Some(ns.to_owned());
                }
            }
        } else if kid == self.k.import_decl {
            self.extract_import(node);
            return;
        } else if kid == self.k.named_module || kid == self.k.module_defn {
            self.extract_module(node);
            return;
        } else if kid == self.k.type_definition {
            self.extract_type_definition(node);
            return;
        } else if kid == self.k.function_or_value_defn {
            self.extract_let_defn(node);
            return;
        } else if kid == self.k.member_defn {
            self.extract_member_defn(node);
            return;
        } else if kid == self.k.application_expression {
            self.extract_application(node);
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
        let after_open = text.strip_prefix("open").unwrap_or(text).trim();
        let target = after_open.strip_prefix("type").map_or(after_open, str::trim);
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

    fn extract_module(&mut self, node: Node<'_>) {
        let name = first_child_of_kind_id(node, self.k.long_identifier)
            .or_else(|| first_child_of_kind_id(node, self.k.identifier))
            .map(|n| node_text_trimmed(n, self.src))
            .filter(|s| !s.is_empty());
        let Some(name) = name else {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                self.visit(child);
            }
            return;
        };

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

        if self.seen_nodes.insert(type_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("fsharp")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("type_kind", json!("module"))
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(&owner_id, &type_id, RelationshipKind::Contains);

        self.type_stack.push((qualified, type_id));
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
        self.type_stack.pop();
    }

    fn extract_type_definition(&mut self, node: Node<'_>) {
        let Some(name_node) = find_descendant_by_kid(node, self.k.type_name) else {
            return;
        };
        let name = first_child_of_kind_id(name_node, self.k.identifier)
            .or_else(|| first_child_of_kind_id(name_node, self.k.long_identifier))
            .map(|n| node_text_trimmed(n, self.src))
            .unwrap_or_else(|| node_text_trimmed(name_node, self.src));
        let name = name.split('<').next().unwrap_or(name).trim();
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

        let type_kind = detect_fsharp_type_kind(node, self.k);

        if self.seen_nodes.insert(type_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&type_id, NodeKind::Type, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("fsharp")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("type_kind", json!(type_kind))
                    .with_prop("is_test", json!(self.is_test)),
            );
        }
        self.add_edge(&owner_id, &type_id, RelationshipKind::Contains);

        self.collect_fsharp_inheritance(node, &type_id, sl);

        self.type_stack.push((qualified, type_id));
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
        self.type_stack.pop();
    }

    fn collect_fsharp_inheritance(&mut self, node: Node<'_>, type_id: &str, line: u32) {
        let kid = node.kind_id();
        if kid == self.k.class_inherits_decl || kid == self.k.interface_implementation {
            let text = node_text_trimmed(node, self.src);
            let rest = text
                .strip_prefix("inherit")
                .or_else(|| text.strip_prefix("interface"))
                .unwrap_or(text)
                .trim();
            let base = rest
                .split(|c: char| c.is_whitespace() || matches!(c, '(' | '<' | '='))
                .next()
                .unwrap_or("")
                .trim();
            if !base.is_empty() {
                self.pf.add_unresolved(
                    UnresolvedRef::new(type_id, base, RelationshipKind::InheritsFrom)
                        .with_line(line),
                );
            }
            return;
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.collect_fsharp_inheritance(child, type_id, line);
        }
    }

    fn extract_let_defn(&mut self, node: Node<'_>) {
        let fn_left = first_child_of_kind_id(node, self.k.function_declaration_left);
        let name = if let Some(left) = fn_left {
            first_child_of_kind_id(left, self.k.long_identifier_or_op)
                .or_else(|| first_child_of_kind_id(left, self.k.identifier))
                .map(|n| node_text_trimmed(n, self.src))
                .filter(|s| !s.is_empty())
        } else if self.current_fn.is_none() {
            find_descendant_by_kid(node, self.k.identifier)
                .map(|n| node_text_trimmed(n, self.src))
                .filter(|s| !s.is_empty() && *s != "_")
        } else {
            None
        };

        let Some(name) = name else {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                self.visit(child);
            }
            return;
        };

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

        let full_text = node_text_trimmed(node, self.src);
        let is_entry =
            full_text.contains("EntryPoint") || (self.current_fn.is_none() && name == "main");

        if self.seen_nodes.insert(fn_id.clone()) {
            self.pf.add_node(
                ExtractedNode::new(&fn_id, NodeKind::Function, name)
                    .with_path(self.file_path)
                    .with_file_path(self.file_path)
                    .with_language("fsharp")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop(
                        "is_test",
                        json!(
                            self.is_test
                                || full_text.contains("[<Fact")
                                || full_text.contains("[<Test")
                        ),
                    ),
            );
        }
        self.add_edge(&owner_id, &fn_id, RelationshipKind::Contains);

        if is_entry {
            let ep_id = ids::entrypoint_id(self.project_name, "fsharp", name);
            if self.seen_nodes.insert(ep_id.clone()) {
                self.pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, name)
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("fsharp")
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

    fn extract_member_defn(&mut self, node: Node<'_>) {
        let method_node = first_child_of_kind_id(node, self.k.method_or_prop_defn).unwrap_or(node);
        let name = find_descendant_by_kid(method_node, self.k.long_identifier_or_op)
            .or_else(|| find_descendant_by_kid(method_node, self.k.identifier))
            .map(|n| node_text_trimmed(n, self.src))
            .map(|s| s.rsplit('.').next().unwrap_or(s))
            .filter(|s| !s.is_empty() && *s != "_");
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
                    .with_language("fsharp")
                    .with_symbol(&qualified)
                    .with_line_range(sl, el)
                    .with_prop("is_test", json!(self.is_test)),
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

    fn extract_application(&mut self, node: Node<'_>) {
        let text = node_text_trimmed(node, self.src);
        let mut parts = text.split_whitespace();
        let Some(callee_raw) = parts.next() else { return };
        let callee = callee_raw.rsplit('.').next().unwrap_or(callee_raw).trim();
        let line = node.start_position().row as u32 + 1;
        let src_id = self
            .current_fn
            .as_deref()
            .unwrap_or(self.file_id)
            .to_owned();

        if matches!(callee, "route" | "routef" | "routeCi" | "subRoute" | "path")
            && let Some(arg) = parts.next()
        {
            let route = arg.trim_matches(|c| matches!(c, '"' | '(' | ')' | ','));
            if route.starts_with('/') {
                let norm = normalize_http_route("", route);
                let ep_id = ids::endpoint_id(self.project_name, "ANY", &norm);
                if self.seen_nodes.insert(ep_id.clone()) {
                    self.pf.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("ANY {norm}"))
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("fsharp")
                            .with_line_range(line, line)
                            .with_prop("http_method", json!("ANY"))
                            .with_prop("route", json!(norm)),
                    );
                }
                self.add_edge(&src_id, &ep_id, RelationshipKind::Exposes);
            }
        }

        if !callee.is_empty()
            && callee.len() <= 80
            && callee
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && self.seen_calls.insert((src_id.clone(), callee.to_owned()))
        {
            self.pf.add_unresolved(
                UnresolvedRef::new(&src_id, callee, RelationshipKind::Calls).with_line(line),
            );
        }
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

fn detect_fsharp_type_kind(node: Node<'_>, k: &FSharpKinds) -> &'static str {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let ckid = child.kind_id();
        if ckid == k.record_type_defn {
            return "record";
        } else if ckid == k.union_type_defn {
            return "union";
        } else if ckid == k.interface_type_defn {
            return "interface";
        } else if ckid == k.enum_type_defn {
            return "enum";
        } else if ckid == k.type_abbrev_defn {
            return "alias";
        }
    }
    "type"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fsharp_module_types_routes_and_entrypoint() {
        let src = r#"
module Acme.Orders

open System.Net.Http
open Giraffe

type OrderStatus =
    | Pending
    | Paid

type Order = { Id: string; Amount: decimal }

type OrderService() =
    interface IOrderService with
        member _.GetOrder id = id

let fetchRemote (client: HttpClient) =
    client.GetAsync("https://inventory.internal:5002/stock")

let webApp =
    choose [
        route "/api/orders" >=> text "ok"
    ]

[<EntryPoint>]
let main argv =
    0
"#;
        let ctx = ParseContext::new("src/Orders.fs", src);
        let pf = FSharpParser.parse(&ctx).expect("F# parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Acme.Orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderStatus"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Order"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderService"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "fetchRemote"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint && n.name == "main"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "ANY /api/orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "inventory.internal:5002"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "System.Net.Http"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "IOrderService"));
    }
}
