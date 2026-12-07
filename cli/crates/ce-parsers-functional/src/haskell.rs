//! Tree-sitter Haskell parser (`.hs`) powered by `arborium-haskell`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `module` declarations, `import` dependencies (`DependsOn`), `data`/`newtype`/`type`/`class`
//! definitions (`Type`), top-level functions (`Function`, with `main` as `EntryPoint`),
//! and outbound HTTP URLs (`ExternalService`).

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

static HASKELL_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| arborium_haskell::language().into());

define_node_kinds! {
    struct HaskellKinds {
        bind => "bind",
        class => "class",
        data_type => "data_type",
        function => "function",
        import => "import",
        module => "module",
        name => "name",
        newtype => "newtype",
        string => "string",
        type_synonym => "type_synonym",
        variable => "variable",
    }
}

static HASKELL_KINDS: LazyLock<HaskellKinds> =
    LazyLock::new(|| HaskellKinds::from_language(&HASKELL_LANGUAGE));

/// Tree-sitter Haskell parser (`.hs`).
pub struct HaskellParser;

impl LanguageParser for HaskellParser {
    fn name(&self) -> &'static str {
        "haskell"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["hs"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("spec.hs")
            || lower.ends_with("test.hs")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&HASKELL_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = HaskellWalk {
            k: &HASKELL_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            is_test,
            module_name: None,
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

struct HaskellWalk<'a, 'b> {
    k: &'static HaskellKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    module_name: Option<String>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    pf: &'b mut ParsedFile,
}

impl HaskellWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.module {
            let text = node_text_trimmed(node, self.src);
            if !text.is_empty() && !text.contains('\n') {
                self.module_name = Some(text.to_owned());
            }
            return;
        }

        if kid == self.k.import {
            if let Some(m) = first_child_of_kind_id(node, self.k.module) {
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

        if kid == self.k.data_type
            || kid == self.k.newtype
            || kid == self.k.type_synonym
            || kid == self.k.class
        {
            if let Some(name_node) = node
                .child_by_field_name("name")
                .or_else(|| first_child_of_kind_id(node, self.k.name))
            {
                let name = node_text_trimmed(name_node, self.src);
                if !name.is_empty() {
                    let qualified = self.qualify(name);
                    let type_id = ids::type_id(self.file_path, &qualified);
                    let (sl, el) = line_range(node);
                    let kind = if kid == self.k.class {
                        "class"
                    } else if kid == self.k.newtype {
                        "newtype"
                    } else if kid == self.k.type_synonym {
                        "alias"
                    } else {
                        "data"
                    };
                    if self.seen_nodes.insert(type_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&type_id, NodeKind::Type, name)
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("haskell")
                                .with_symbol(&qualified)
                                .with_line_range(sl, el)
                                .with_prop("type_kind", json!(kind))
                                .with_prop("is_test", json!(self.is_test)),
                        );
                    }
                    self.add_edge(self.file_id, &type_id, RelationshipKind::Contains);
                }
            }
            return;
        }

        if (kid == self.k.function || (kid == self.k.bind && self.current_fn.is_none()))
            && let Some(name_node) = node
                .child_by_field_name("name")
                .or_else(|| first_child_of_kind_id(node, self.k.variable))
        {
            let name = node_text_trimmed(name_node, self.src);
            if !name.is_empty() {
                let qualified = self.qualify(name);
                let fn_id = ids::function_id(self.file_path, &qualified);
                let (sl, el) = line_range(node);
                if self.seen_nodes.insert(fn_id.clone()) {
                    self.pf.add_node(
                        ExtractedNode::new(&fn_id, NodeKind::Function, name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("haskell")
                            .with_symbol(&qualified)
                            .with_line_range(sl, el)
                            .with_prop("is_test", json!(self.is_test)),
                    );
                }
                self.add_edge(self.file_id, &fn_id, RelationshipKind::Contains);

                if name == "main" {
                    let ep_id = ids::entrypoint_id(self.project_name, "haskell", "main");
                    if self.seen_nodes.insert(ep_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("haskell")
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
                return;
            }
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
        if let Some(ref m) = self.module_name {
            format!("{m}.{name}")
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
    fn parses_haskell_module_types_functions_and_http() {
        let src = r#"
module Acme.Orders where

import Data.Text (Text)
import Network.HTTP.Simple

data Order = Order Int Text

fetchOrders :: IO ()
fetchOrders = do
  let url = "https://orders.internal/v1"
  putStrLn url

main :: IO ()
main = fetchOrders
"#;
        let ctx = ParseContext::new("src/Acme/Orders.hs", src);
        let pf = HaskellParser.parse(&ctx).expect("Haskell parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Order"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "fetchOrders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint && n.name == "main"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "orders.internal"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Data.Text"));
    }
}
