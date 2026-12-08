//! Tree-sitter Elixir parser (`.ex`, `.exs`) powered by `arborium-elixir`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `defmodule`/`defprotocol`/`defimpl` types, `def`/`defp`/`defmacro` functions,
//! `use`/`import`/`alias`/`require` dependencies, Phoenix HTTP/LiveView routes (`Endpoint`),
//! Ecto `schema "table"` definitions (`Table`), outbound HTTP URLs (`ExternalService`), and calls.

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

static ELIXIR_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_elixir::language().into());

define_node_kinds! {
    struct ElixirKinds {
        arguments => "arguments",
        call => "call",
        do_block => "do_block",
        string => "string",
    }
}

static ELIXIR_KINDS: LazyLock<ElixirKinds> =
    LazyLock::new(|| ElixirKinds::from_language(&ELIXIR_LANGUAGE));

/// Tree-sitter Elixir parser (`.ex`, `.exs`).
pub struct ElixirParser;

impl LanguageParser for ElixirParser {
    fn name(&self) -> &'static str {
        "elixir"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["ex", "exs"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.exs") || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&ELIXIR_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = ElixirWalk {
            k: &ELIXIR_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            is_test,
            module_stack: Vec::new(),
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

struct ElixirWalk<'a, 'b> {
    k: &'static ElixirKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    module_stack: Vec<(String, String)>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl ElixirWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.call {
            if self.handle_call(node) {
                return;
            }
        } else if kid == self.k.string {
            self.check_http_url_literal(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_call(&mut self, node: Node<'_>) -> bool {
        let Some(target) = node.child_by_field_name("target") else {
            return false;
        };
        let target_text = node_text_trimmed(target, self.src);
        let args_node = child_of_kind(node, self.k.arguments);
        let do_node = child_of_kind(node, self.k.do_block);
        let (sl, el) = line_range(node);

        match target_text {
            "defmodule" | "defprotocol" | "defimpl" => {
                let mod_name = args_node
                    .and_then(|a| first_named_arg_text(a, self.src))
                    .map(|s| s.trim().to_owned());
                let Some(mod_name) = mod_name.filter(|s| !s.is_empty()) else {
                    return false;
                };
                let qualified = if let Some((parent, _)) = self.module_stack.last() {
                    format!("{parent}.{mod_name}")
                } else {
                    mod_name.clone()
                };
                let type_id = ids::type_id(self.file_path, &qualified);
                let owner_id = self
                    .module_stack
                    .last()
                    .map_or(self.file_id, |(_, id)| id.as_str())
                    .to_owned();
                let type_kind = match target_text {
                    "defprotocol" => "protocol",
                    "defimpl" => "impl",
                    _ => "module",
                };
                if self.seen_nodes.insert(type_id.clone()) {
                    self.pf.add_node(
                        ExtractedNode::new(&type_id, NodeKind::Type, &mod_name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("elixir")
                            .with_symbol(&qualified)
                            .with_line_range(sl, el)
                            .with_prop("type_kind", json!(type_kind))
                            .with_prop("is_test", json!(self.is_test)),
                    );
                }
                self.add_edge(&owner_id, &type_id, RelationshipKind::Contains);

                self.module_stack.push((qualified, type_id));
                if let Some(body) = do_node {
                    self.visit(body);
                }
                self.module_stack.pop();
                return true;
            }
            "def" | "defp" | "defmacro" | "defmacrop" | "defdelegate" => {
                let fn_name = args_node.and_then(|a| extract_elixir_def_name(a, self.src));
                let Some(fn_name) = fn_name.filter(|s| !s.is_empty()) else {
                    return false;
                };
                let qualified = if let Some((parent, _)) = self.module_stack.last() {
                    format!("{parent}.{fn_name}")
                } else {
                    fn_name.clone()
                };
                let fn_id = ids::function_id(self.file_path, &qualified);
                let owner_id = self
                    .module_stack
                    .last()
                    .map_or(self.file_id, |(_, id)| id.as_str())
                    .to_owned();

                if self.seen_nodes.insert(fn_id.clone()) {
                    self.pf.add_node(
                        ExtractedNode::new(&fn_id, NodeKind::Function, &fn_name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("elixir")
                            .with_symbol(&qualified)
                            .with_line_range(sl, el)
                            .with_prop(
                                "visibility",
                                json!(if target_text.ends_with('p') {
                                    "private"
                                } else {
                                    "public"
                                }),
                            )
                            .with_prop("is_test", json!(self.is_test)),
                    );
                }
                self.add_edge(&owner_id, &fn_id, RelationshipKind::Contains);

                let prev_fn = self.current_fn.replace(fn_id);
                if let Some(body) = do_node {
                    self.visit(body);
                }
                self.current_fn = prev_fn;
                return true;
            }
            "use" | "import" | "alias" | "require" => {
                if let Some(a) = args_node
                    && let Some(raw) = first_named_arg_text(a, self.src)
                {
                    let mod_ref = raw.split(',').next().unwrap_or(raw).trim();
                    if !mod_ref.is_empty() && self.seen_imports.insert(mod_ref.to_owned()) {
                        self.pf.add_unresolved(
                            UnresolvedRef::new(self.file_id, mod_ref, RelationshipKind::DependsOn)
                                .with_line(sl),
                        );
                    }
                }
                return false;
            }
            "schema" => {
                if let Some(a) = args_node
                    && let Some(raw) = first_named_arg_text(a, self.src)
                {
                    let tbl = raw.trim().trim_matches('"');
                    if !tbl.is_empty() && !tbl.contains(' ') {
                        let tbl_id = ids::table_id(tbl);
                        if self.seen_nodes.insert(tbl_id.clone()) {
                            self.pf.add_node(
                                ExtractedNode::new(&tbl_id, NodeKind::Table, tbl)
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language("elixir")
                                    .with_line_range(sl, el)
                                    .with_prop("orm", json!("ecto")),
                            );
                        }
                        let owner_id = self
                            .module_stack
                            .last()
                            .map_or(self.file_id, |(_, id)| id.as_str())
                            .to_owned();
                        self.add_edge(&owner_id, &tbl_id, RelationshipKind::QueriesDb);
                    }
                }
                return false;
            }
            "get" | "post" | "put" | "delete" | "patch" | "options" | "head" | "live"
            | "forward" => {
                if let Some(a) = args_node
                    && let Some(raw) = first_named_arg_text(a, self.src)
                {
                    let route = raw.trim().trim_matches('"');
                    if route.starts_with('/') {
                        let norm = normalize_http_route("", route);
                        let verb = match target_text {
                            "live" => "GET",
                            "forward" => "ANY",
                            v => v,
                        }
                        .to_ascii_uppercase();
                        let ep_id = ids::endpoint_id(self.project_name, &verb, &norm);
                        if self.seen_nodes.insert(ep_id.clone()) {
                            self.pf.add_node(
                                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {norm}"))
                                    .with_path(self.file_path)
                                    .with_file_path(self.file_path)
                                    .with_language("elixir")
                                    .with_line_range(sl, sl)
                                    .with_prop("http_method", json!(verb))
                                    .with_prop("route", json!(norm)),
                            );
                        }
                        let src_id = self
                            .current_fn
                            .as_deref()
                            .or_else(|| self.module_stack.last().map(|(_, id)| id.as_str()))
                            .unwrap_or(self.file_id)
                            .to_owned();
                        self.add_edge(&src_id, &ep_id, RelationshipKind::Exposes);
                    }
                }
            }
            _ => {}
        }

        let short = target_text.rsplit('.').next().unwrap_or(target_text).trim();
        if !short.is_empty()
            && short.len() <= 80
            && !matches!(
                short,
                "if" | "unless"
                    | "case"
                    | "cond"
                    | "with"
                    | "for"
                    | "try"
                    | "receive"
                    | "fn"
                    | "quote"
                    | "unquote"
                    | "test"
                    | "describe"
                    | "setup"
                    | "assert"
                    | "refute"
                    | "field"
                    | "belongs_to"
                    | "has_many"
                    | "has_one"
                    | "timestamps"
                    | "pipe_through"
                    | "scope"
                    | "pipeline"
                    | "plug"
            )
        {
            let src_id = self
                .current_fn
                .as_deref()
                .unwrap_or(self.file_id)
                .to_owned();
            if self.seen_calls.insert((src_id.clone(), short.to_owned())) {
                self.pf.add_unresolved(
                    UnresolvedRef::new(&src_id, short, RelationshipKind::Calls).with_line(sl),
                );
            }
        }

        false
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

fn child_of_kind<'a>(node: Node<'a>, kid: u16) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|child| child.kind_id() == kid)
}

fn first_named_arg_text<'a>(args: Node<'a>, src: &'a str) -> Option<&'a str> {
    let mut cursor = args.walk();
    for child in args.named_children(&mut cursor) {
        let t = node_text_trimmed(child, src);
        if !t.is_empty() {
            return Some(t);
        }
    }
    None
}

fn extract_elixir_def_name(args: Node<'_>, src: &str) -> Option<String> {
    let first = first_named_arg_text(args, src)?;
    let before_when = first.split(" when ").next().unwrap_or(first);
    let name = before_when.split('(').next().unwrap_or(before_when).trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_elixir_module_ecto_phoenix_and_http() {
        let src = r#"
defmodule Acme.Orders do
  use Ecto.Schema
  alias Acme.Billing

  schema "orders" do
    field :total, :integer
  end

  def create_order(params) do
    Req.post!("https://payments.internal:8443/charge", json: params)
    Billing.record(params)
  end
end

defmodule AcmeWeb.Router do
  use AcmeWeb, :router

  scope "/api", AcmeWeb do
    get "/orders", OrderController, :index
    post "/orders", OrderController, :create
  end
end
"#;
        let ctx = ParseContext::new("lib/acme/orders.ex", src);
        let pf = ElixirParser.parse(&ctx).expect("Elixir parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Acme.Orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "create_order"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "POST /orders"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "payments.internal:8443"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Ecto.Schema"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "Acme.Billing"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::Calls && r.target_name == "record"));
    }
}
