//! Tree-sitter Clojure / ClojureScript parser (`.clj`, `.cljs`, `.cljc`) powered by `arborium-clojure`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `(ns ...)` namespaces and `:require` dependencies (`DependsOn`), `defprotocol`/`defrecord`/
//! `deftype` types (`Type`), `defn`/`defn-`/`defmacro` functions (`Function`, `-main` as
//! `EntryPoint`), Compojure HTTP routes (`GET`/`POST`/`PUT`/`DELETE` -> `Endpoint`),
//! outbound HTTP URLs (`ExternalService`), and calls.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, emit_external_service_call, extract_file_node, ids, is_test_file_path,
    line_range, node_text_trimmed, normalize_http_route, parse_tree, ExtractedEdge, ExtractedNode,
    LanguageParser, NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind,
    UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static CLOJURE_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| arborium_clojure::language().into());

define_node_kinds! {
    struct ClojureKinds {
        list_lit => "list_lit",
        str_lit => "str_lit",
        sym_lit => "sym_lit",
        vec_lit => "vec_lit",
    }
}

static CLOJURE_KINDS: LazyLock<ClojureKinds> =
    LazyLock::new(|| ClojureKinds::from_language(&CLOJURE_LANGUAGE));

/// Tree-sitter Clojure / ClojureScript parser (`.clj`, `.cljs`, `.cljc`).
pub struct ClojureParser;

impl LanguageParser for ClojureParser {
    fn name(&self) -> &'static str {
        "clojure"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["clj", "cljs", "cljc"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.clj")
            || lower.ends_with("_test.cljs")
            || lower.ends_with("_test.cljc")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&CLOJURE_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = ClojureWalk {
            k: &CLOJURE_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            is_test,
            namespace_name: None,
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

struct ClojureWalk<'a, 'b> {
    k: &'static ClojureKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    namespace_name: Option<String>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl ClojureWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.list_lit {
            if self.handle_list(node) {
                return;
            }
        } else if kid == self.k.str_lit {
            self.check_http_url_literal(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_list(&mut self, node: Node<'_>) -> bool {
        let mut cursor = node.walk();
        let named: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
        let Some(&head) = named.first() else {
            return false;
        };
        if head.kind_id() != self.k.sym_lit {
            return false;
        }
        let op = node_text_trimmed(head, self.src);
        let (sl, el) = line_range(node);

        match op {
            "ns" => {
                if let Some(&ns_node) = named.get(1) {
                    let ns = node_text_trimmed(ns_node, self.src);
                    if !ns.is_empty() {
                        self.namespace_name = Some(ns.to_owned());
                    }
                }
                for &clause in named.iter().skip(2) {
                    self.extract_ns_requires(clause, sl);
                }
                return true;
            }
            "defprotocol" | "defrecord" | "deftype" | "definterface" => {
                if let Some(&name_node) = named.get(1) {
                    let name = node_text_trimmed(name_node, self.src);
                    if !name.is_empty() {
                        let qualified = self.qualify(name);
                        let type_id = ids::type_id(self.file_path, &qualified);
                        if self.seen_nodes.insert(type_id.clone()) {
                            self.pf.add_node(
                                ExtractedNode::new(&type_id, NodeKind::Type, name)
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language("clojure")
                                    .with_symbol(&qualified)
                                    .with_line_range(sl, el)
                                    .with_prop("type_kind", json!(op.trim_start_matches("def")))
                                    .with_prop("is_test", json!(self.is_test)),
                            );
                        }
                        self.add_edge(self.file_id, &type_id, RelationshipKind::Contains);
                    }
                }
                return false;
            }
            "defn" | "defn-" | "defmacro" | "defmulti" | "defmethod" => {
                if let Some(&name_node) = named.get(1) {
                    let name = node_text_trimmed(name_node, self.src);
                    if !name.is_empty() {
                        let qualified = self.qualify(name);
                        let fn_id = ids::function_id(self.file_path, &qualified);
                        if self.seen_nodes.insert(fn_id.clone()) {
                            self.pf.add_node(
                                ExtractedNode::new(&fn_id, NodeKind::Function, name)
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language("clojure")
                                    .with_symbol(&qualified)
                                    .with_line_range(sl, el)
                                    .with_prop("is_test", json!(self.is_test)),
                            );
                        }
                        self.add_edge(self.file_id, &fn_id, RelationshipKind::Contains);

                        if name == "-main" {
                            let ep_id = ids::entrypoint_id(self.project_name, "clojure", "-main");
                            if self.seen_nodes.insert(ep_id.clone()) {
                                self.pf.add_node(
                                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "-main")
                                        .with_path(self.file_path)
                                        .with_file_path(self.file_path)
                                        .with_language("clojure")
                                        .with_line_range(sl, el),
                                );
                            }
                            self.add_edge(&ep_id, &fn_id, RelationshipKind::Calls);
                        }

                        let prev_fn = self.current_fn.replace(fn_id);
                        for &child in named.iter().skip(2) {
                            self.visit(child);
                        }
                        self.current_fn = prev_fn;
                        return true;
                    }
                }
            }
            "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "ANY" => {
                if let Some(&arg) = named.get(1)
                    && arg.kind_id() == self.k.str_lit
                {
                    let route = node_text_trimmed(arg, self.src).trim_matches('"');
                    if route.starts_with('/') {
                        let norm = normalize_http_route("", route);
                        let ep_id = ids::endpoint_id(self.project_name, op, &norm);
                        if self.seen_nodes.insert(ep_id.clone()) {
                            self.pf.add_node(
                                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{op} {norm}"))
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language("clojure")
                                    .with_line_range(sl, sl)
                                    .with_prop("http_method", json!(op))
                                    .with_prop("route", json!(norm)),
                            );
                        }
                        let src_id = self
                            .current_fn
                            .as_deref()
                            .unwrap_or(self.file_id)
                            .to_owned();
                        self.add_edge(&src_id, &ep_id, RelationshipKind::Exposes);
                    }
                }
            }
            _ => {
                if !matches!(
                    op,
                    "let" | "if" | "when" | "cond" | "do" | "fn" | "loop" | "recur" | "def"
                        | "quote" | "try" | "catch" | "finally" | "->" | "->>"
                ) {
                    let short = op.rsplit('/').next().unwrap_or(op).trim();
                    if !short.is_empty() && short.len() <= 80 {
                        let src_id = self
                            .current_fn
                            .as_deref()
                            .unwrap_or(self.file_id)
                            .to_owned();
                        if self.seen_calls.insert((src_id.clone(), short.to_owned())) {
                            self.pf.add_unresolved(
                                UnresolvedRef::new(&src_id, short, RelationshipKind::Calls)
                                    .with_line(sl),
                            );
                        }
                    }
                }
            }
        }
        false
    }

    fn extract_ns_requires(&mut self, clause: Node<'_>, line: u32) {
        if clause.kind_id() != self.k.list_lit {
            return;
        }
        let text = node_text_trimmed(clause, self.src);
        if !text.contains(":require") && !text.contains(":use") && !text.contains(":import") {
            return;
        }
        let mut cursor = clause.walk();
        for child in clause.named_children(&mut cursor) {
            let target = if child.kind_id() == self.k.vec_lit || child.kind_id() == self.k.list_lit {
                let mut ic = child.walk();
                child
                    .named_children(&mut ic)
                    .find(|n| n.kind_id() == self.k.sym_lit)
                    .map(|n| node_text_trimmed(n, self.src))
            } else if child.kind_id() == self.k.sym_lit {
                Some(node_text_trimmed(child, self.src))
            } else {
                None
            };
            if let Some(t) = target
                && !t.is_empty()
                && !t.starts_with(':')
                && self.seen_imports.insert(t.to_owned())
            {
                self.pf.add_unresolved(
                    UnresolvedRef::new(self.file_id, t, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
        }
    }

    fn qualify(&self, name: &str) -> String {
        if let Some(ref ns) = self.namespace_name {
            format!("{ns}/{name}")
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
    fn parses_clojure_ns_defn_routes_and_http() {
        let src = r#"
(ns acme.orders
  (:require [compojure.core :refer [defroutes GET]]
            [clj-http.client :as http]))

(defrecord Order [id total])

(defn fetch-remote []
  (http/get "https://billing.internal/api/status"))

(defroutes app-routes
  (GET "/api/orders" [] (fetch-remote)))

(defn -main [& args]
  (fetch-remote))
"#;
        let ctx = ParseContext::new("src/acme/orders.clj", src);
        let pf = ClojureParser.parse(&ctx).expect("Clojure parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Order"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "fetch-remote"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint && n.name == "-main"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /api/orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "billing.internal"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "compojure.core"));
    }
}
