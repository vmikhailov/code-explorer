//! Tree-sitter OCaml parser (`.ml`, `.mli`) powered by `arborium-ocaml`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `open` dependencies (`DependsOn`), `module` and `type` definitions (`Type`),
//! `let` bindings (`Function`), and outbound HTTP URLs (`ExternalService`).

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

static OCAML_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_ocaml::language().into());

define_node_kinds! {
    struct OcamlKinds {
        let_binding => "let_binding",
        module_binding => "module_binding",
        module_definition => "module_definition",
        module_name => "module_name",
        module_path => "module_path",
        open_module => "open_module",
        string => "string",
        type_binding => "type_binding",
        type_definition => "type_definition",
        value_definition => "value_definition",
    }
}

static OCAML_KINDS: LazyLock<OcamlKinds> =
    LazyLock::new(|| OcamlKinds::from_language(&OCAML_LANGUAGE));

/// Tree-sitter OCaml parser (`.ml`, `.mli`).
pub struct OcamlParser;

impl LanguageParser for OcamlParser {
    fn name(&self) -> &'static str {
        "ocaml"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["ml", "mli"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.ml")
            || lower.starts_with("test_")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&OCAML_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);

        let mut walk = OcamlWalk {
            k: &OCAML_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            is_test,
            module_stack: Vec::new(),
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

struct OcamlWalk<'a, 'b> {
    k: &'static OcamlKinds,
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    is_test: bool,
    module_stack: Vec<(String, String)>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    pf: &'b mut ParsedFile,
}

impl OcamlWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.open_module {
            if let Some(m) = first_child_of_kind_id(node, self.k.module_path)
                .or_else(|| first_child_of_kind_id(node, self.k.module_name))
            {
                let target = node_text_trimmed(m, self.src);
                if !target.is_empty() && self.seen_imports.insert(target.to_owned()) {
                    let line = node.start_position().row as u32 + 1;
                    self.pf.add_unresolved(
                        UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                            .with_line(line),
                    );
                }
            }
            return;
        }

        if kid == self.k.module_definition
            && let Some(binding) = first_child_of_kind_id(node, self.k.module_binding)
            && let Some(name_node) = binding
                .child_by_field_name("name")
                .or_else(|| first_child_of_kind_id(binding, self.k.module_name))
        {
            let name = node_text_trimmed(name_node, self.src);
            if !name.is_empty() {
                let qualified = self.qualify(name);
                let type_id = ids::type_id(self.file_path, &qualified);
                let (sl, el) = line_range(node);
                let owner = self
                    .module_stack
                    .last()
                    .map_or(self.file_id, |(_, id)| id.as_str())
                    .to_owned();
                if self.seen_nodes.insert(type_id.clone()) {
                    self.pf.add_node(
                        ExtractedNode::new(&type_id, NodeKind::Type, name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("ocaml")
                            .with_symbol(&qualified)
                            .with_line_range(sl, el)
                            .with_prop("type_kind", json!("module"))
                            .with_prop("is_test", json!(self.is_test)),
                    );
                }
                self.add_edge(&owner, &type_id, RelationshipKind::Contains);

                self.module_stack.push((qualified, type_id));
                let mut cursor = binding.walk();
                for child in binding.children(&mut cursor) {
                    self.visit(child);
                }
                self.module_stack.pop();
                return;
            }
        }

        if kid == self.k.type_definition {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind_id() == self.k.type_binding
                    && let Some(name_node) = child.child_by_field_name("name")
                {
                    let name = node_text_trimmed(name_node, self.src);
                    if !name.is_empty() {
                        let qualified = self.qualify(name);
                        let type_id = ids::type_id(self.file_path, &qualified);
                        let (sl, el) = line_range(child);
                        let owner = self
                            .module_stack
                            .last()
                            .map_or(self.file_id, |(_, id)| id.as_str())
                            .to_owned();
                        if self.seen_nodes.insert(type_id.clone()) {
                            self.pf.add_node(
                                ExtractedNode::new(&type_id, NodeKind::Type, name)
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language("ocaml")
                                    .with_symbol(&qualified)
                                    .with_line_range(sl, el)
                                    .with_prop("type_kind", json!("type"))
                                    .with_prop("is_test", json!(self.is_test)),
                            );
                        }
                        self.add_edge(&owner, &type_id, RelationshipKind::Contains);
                    }
                }
            }
            return;
        }

        if kid == self.k.value_definition {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if child.kind_id() == self.k.let_binding
                    && let Some(pat) = child.child_by_field_name("pattern")
                {
                    let name = node_text_trimmed(pat, self.src);
                    if !name.is_empty()
                        && name != "_"
                        && !name.contains(' ')
                        && !name.starts_with('(')
                    {
                        let qualified = self.qualify(name);
                        let fn_id = ids::function_id(self.file_path, &qualified);
                        let (sl, el) = line_range(child);
                        let owner = self
                            .module_stack
                            .last()
                            .map_or(self.file_id, |(_, id)| id.as_str())
                            .to_owned();
                        if self.seen_nodes.insert(fn_id.clone()) {
                            self.pf.add_node(
                                ExtractedNode::new(&fn_id, NodeKind::Function, name)
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language("ocaml")
                                    .with_symbol(&qualified)
                                    .with_line_range(sl, el)
                                    .with_prop("is_test", json!(self.is_test)),
                            );
                        }
                        self.add_edge(&owner, &fn_id, RelationshipKind::Contains);

                        let prev_fn = self.current_fn.replace(fn_id);
                        if let Some(body) = child.child_by_field_name("body") {
                            self.visit(body);
                        }
                        self.current_fn = prev_fn;
                    }
                }
            }
            return;
        }

        if kid == self.k.string {
            self.check_http_url_literal(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn qualify(&self, name: &str) -> String {
        if let Some((parent, _)) = self.module_stack.last() {
            format!("{parent}.{name}")
        } else {
            name.to_owned()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ocaml_modules_types_let_and_http() {
        let src = r#"
open Lwt.Syntax

module Orders = struct
  type order = { id : string; total : int }

  let fetch_orders () =
    let _url = "https://billing.internal/v1/orders" in
    Lwt.return_unit
end
"#;
        let ctx = ParseContext::new("lib/orders.ml", src);
        let pf = OcamlParser.parse(&ctx).expect("OCaml parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "order"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "fetch_orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "billing.internal"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Lwt.Syntax"));
    }
}
