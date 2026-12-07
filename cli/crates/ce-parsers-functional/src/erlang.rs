//! Tree-sitter Erlang parser (`.erl`, `.hrl`) powered by `arborium-erlang`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `-module(...)` types, `-behaviour(...)` inheritance (`InheritsFrom`), `-include`/`-include_lib`/
//! `-import` dependencies (`DependsOn`), `-record(...)` types, function definitions (`Function`),
//! outbound HTTP URLs (`ExternalService`), and calls (`Calls`).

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

static ERLANG_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_erlang::language().into());

define_node_kinds! {
    struct ErlangKinds {
        atom => "atom",
        behaviour_attribute => "behaviour_attribute",
        call => "call",
        fun_decl => "fun_decl",
        function_clause => "function_clause",
        import_attribute => "import_attribute",
        module_attribute => "module_attribute",
        pp_include => "pp_include",
        pp_include_lib => "pp_include_lib",
        record_decl => "record_decl",
        string => "string",
    }
}

static ERLANG_KINDS: LazyLock<ErlangKinds> =
    LazyLock::new(|| ErlangKinds::from_language(&ERLANG_LANGUAGE));

/// Tree-sitter Erlang parser (`.erl`, `.hrl`).
pub struct ErlangParser;

impl LanguageParser for ErlangParser {
    fn name(&self) -> &'static str {
        "erlang"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["erl", "hrl"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_tests.erl")
            || lower.ends_with("_suite.erl")
            || is_test_file_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&ERLANG_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let is_test = self.is_test_file(ctx.file_path);

        let mut walk = ErlangWalk {
            k: &ERLANG_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            src: ctx.source,
            is_test,
            module_name: None,
            module_id: None,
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

struct ErlangWalk<'a, 'b> {
    k: &'static ErlangKinds,
    file_path: &'a str,
    file_id: &'a str,
    src: &'a str,
    is_test: bool,
    module_name: Option<String>,
    module_id: Option<String>,
    current_fn: Option<String>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    seen_imports: FxHashSet<String>,
    seen_calls: FxHashSet<(String, String)>,
    pf: &'b mut ParsedFile,
}

impl ErlangWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.module_attribute {
            if let Some(a) = first_child_of_kind_id(node, self.k.atom) {
                let name = node_text_trimmed(a, self.src);
                if !name.is_empty() {
                    let type_id = ids::type_id(self.file_path, name);
                    let (sl, el) = line_range(node);
                    if self.seen_nodes.insert(type_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&type_id, NodeKind::Type, name)
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("erlang")
                                .with_symbol(name)
                                .with_line_range(sl, el)
                                .with_prop("type_kind", json!("module"))
                                .with_prop("is_test", json!(self.is_test)),
                        );
                    }
                    self.add_edge(self.file_id, &type_id, RelationshipKind::Contains);
                    self.module_name = Some(name.to_owned());
                    self.module_id = Some(type_id);
                }
            }
            return;
        }

        if kid == self.k.behaviour_attribute {
            if let Some(a) = first_child_of_kind_id(node, self.k.atom) {
                let beh = node_text_trimmed(a, self.src);
                if !beh.is_empty() {
                    let src_id = self.module_id.as_deref().unwrap_or(self.file_id);
                    let line = node.start_position().row as u32 + 1;
                    self.pf.add_unresolved(
                        UnresolvedRef::new(src_id, beh, RelationshipKind::InheritsFrom)
                            .with_line(line),
                    );
                }
            }
            return;
        }

        if kid == self.k.pp_include || kid == self.k.pp_include_lib || kid == self.k.import_attribute
        {
            let target = first_child_of_kind_id(node, self.k.string)
                .or_else(|| first_child_of_kind_id(node, self.k.atom))
                .map(|n| node_text_trimmed(n, self.src).trim_matches('"'));
            if let Some(t) = target
                && !t.is_empty()
                && self.seen_imports.insert(t.to_owned())
            {
                let line = node.start_position().row as u32 + 1;
                self.pf.add_unresolved(
                    UnresolvedRef::new(self.file_id, t, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
            return;
        }

        if kid == self.k.record_decl {
            if let Some(a) = first_child_of_kind_id(node, self.k.atom) {
                let name = node_text_trimmed(a, self.src);
                if !name.is_empty() {
                    let type_id = ids::type_id(self.file_path, name);
                    let (sl, el) = line_range(node);
                    if self.seen_nodes.insert(type_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&type_id, NodeKind::Type, name)
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("erlang")
                                .with_symbol(name)
                                .with_line_range(sl, el)
                                .with_prop("type_kind", json!("record")),
                        );
                    }
                    let owner = self.module_id.as_deref().unwrap_or(self.file_id).to_owned();
                    self.add_edge(&owner, &type_id, RelationshipKind::Contains);
                }
            }
            return;
        }

        if kid == self.k.fun_decl
            && let Some(clause) = first_child_of_kind_id(node, self.k.function_clause)
            && let Some(a) = first_child_of_kind_id(clause, self.k.atom)
        {
            let name = node_text_trimmed(a, self.src);
            if !name.is_empty() {
                let qualified = if let Some(ref m) = self.module_name {
                    format!("{m}:{name}")
                } else {
                    name.to_owned()
                };
                let fn_id = ids::function_id(self.file_path, &qualified);
                let (sl, el) = line_range(node);
                if self.seen_nodes.insert(fn_id.clone()) {
                    self.pf.add_node(
                        ExtractedNode::new(&fn_id, NodeKind::Function, name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("erlang")
                            .with_symbol(&qualified)
                            .with_line_range(sl, el)
                            .with_prop("is_test", json!(self.is_test)),
                    );
                }
                let owner = self.module_id.as_deref().unwrap_or(self.file_id).to_owned();
                self.add_edge(&owner, &fn_id, RelationshipKind::Contains);

                let prev_fn = self.current_fn.replace(fn_id);
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    self.visit(child);
                }
                self.current_fn = prev_fn;
                return;
            }
        }

        if kid == self.k.call {
            if let Some(expr) = node.child_by_field_name("expr") {
                let raw = node_text_trimmed(expr, self.src);
                let short = raw.rsplit(':').next().unwrap_or(raw).trim();
                if !short.is_empty() && short.len() <= 80 {
                    let src_id = self
                        .current_fn
                        .as_deref()
                        .unwrap_or(self.file_id)
                        .to_owned();
                    let line = node.start_position().row as u32 + 1;
                    if self.seen_calls.insert((src_id.clone(), short.to_owned())) {
                        self.pf.add_unresolved(
                            UnresolvedRef::new(&src_id, short, RelationshipKind::Calls)
                                .with_line(line),
                        );
                    }
                }
            }
        } else if kid == self.k.string {
            self.check_http_url_literal(node);
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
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
    fn parses_erlang_module_behaviour_records_and_calls() {
        let src = r#"
-module(order_worker).
-behaviour(gen_server).
-include_lib("kernel/include/logger.hrl").
-record(order, {id, total}).

handle_call(fetch, _From, State) ->
    httpc:request("https://warehouse.internal/stock"),
    {reply, ok, State}.
"#;
        let ctx = ParseContext::new("src/order_worker.erl", src);
        let pf = ErlangParser.parse(&ctx).expect("Erlang parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "order_worker"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "order"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "handle_call"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::ExternalService && n.name == "warehouse.internal"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "gen_server"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "kernel/include/logger.hrl"));
    }
}
