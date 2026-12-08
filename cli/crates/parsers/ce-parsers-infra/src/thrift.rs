//! Tree-sitter Apache Thrift IDL parser (`.thrift`) powered by `arborium-thrift`.
//!
//! Uses pre-resolved `u16` `kind_id()` tables (`define_node_kinds!`, `SIG-RS-C-001`) to extract
//! `include` dependencies (`DependsOn`), `service` contracts (`Type` + RPC `Endpoint` methods),
//! and `struct`/`union`/`enum`/`exception`/`typedef` types.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, line_range,
    node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static THRIFT_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_thrift::language().into());

define_node_kinds! {
    struct ThriftKinds {
        enum_definition => "enum_definition",
        exception_definition => "exception_definition",
        function_definition => "function_definition",
        identifier => "identifier",
        include_statement => "include_statement",
        service_definition => "service_definition",
        string => "string",
        struct_definition => "struct_definition",
        typedef_definition => "typedef_definition",
        union_definition => "union_definition",
    }
}

static THRIFT_KINDS: LazyLock<ThriftKinds> =
    LazyLock::new(|| ThriftKinds::from_language(&THRIFT_LANGUAGE));

/// Tree-sitter Apache Thrift IDL parser (`.thrift`).
pub struct ThriftParser;

impl LanguageParser for ThriftParser {
    fn name(&self) -> &'static str {
        "thrift"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["thrift"]
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&THRIFT_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = ThriftWalk {
            k: &THRIFT_KINDS,
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            current_service: None,
            seen_nodes: FxHashSet::default(),
            seen_edges: FxHashSet::default(),
            pf: &mut pf,
        };
        walk.visit(tree.root_node());
        Ok(pf)
    }
}

struct ThriftWalk<'a, 'b> {
    k: &'static ThriftKinds,
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    current_service: Option<(String, String)>,
    seen_nodes: FxHashSet<String>,
    seen_edges: FxHashSet<(String, String, RelationshipKind)>,
    pf: &'b mut ParsedFile,
}

impl ThriftWalk<'_, '_> {
    fn visit(&mut self, node: Node<'_>) {
        let kid = node.kind_id();

        if kid == self.k.include_statement {
            if let Some(s) = first_child_of_kind_id(node, self.k.string) {
                let target = node_text_trimmed(s, self.src).trim_matches(|c| c == '"' || c == '\'');
                if !target.is_empty() {
                    let line = node.start_position().row as u32 + 1;
                    self.pf.add_unresolved(
                        UnresolvedRef::new(self.file_id, target, RelationshipKind::DependsOn)
                            .with_line(line),
                    );
                }
            }
            return;
        }

        if kid == self.k.service_definition {
            let Some(name_node) = first_child_of_kind_id(node, self.k.identifier) else {
                return;
            };
            let name = node_text_trimmed(name_node, self.src);
            if name.is_empty() {
                return;
            }
            let type_id = ids::type_id(self.file_path, name);
            let (sl, el) = line_range(node);
            if self.seen_nodes.insert(type_id.clone()) {
                self.pf.add_node(
                    ExtractedNode::new(&type_id, NodeKind::Type, name)
                        .with_path(self.file_path)
                        .with_file_path(self.file_path)
                        .with_language("thrift")
                        .with_symbol(name)
                        .with_line_range(sl, el)
                        .with_prop("type_kind", json!("service")),
                );
            }
            self.add_edge(self.file_id, &type_id, RelationshipKind::Contains);

            self.current_service = Some((name.to_owned(), type_id));
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                self.visit(child);
            }
            self.current_service = None;
            return;
        }

        if kid == self.k.function_definition {
            if let Some(name_node) = first_child_of_kind_id(node, self.k.identifier) {
                let method = node_text_trimmed(name_node, self.src);
                if !method.is_empty() {
                    let (sl, el) = line_range(node);
                    let route = if let Some((svc, _)) = &self.current_service {
                        format!("/{svc}/{method}")
                    } else {
                        format!("/{method}")
                    };
                    let ep_id = ids::endpoint_id(self.project_name, "THRIFT", &route);
                    if self.seen_nodes.insert(ep_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("THRIFT {route}"))
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("thrift")
                                .with_line_range(sl, el)
                                .with_prop("protocol", json!("thrift")),
                        );
                    }
                    let owner = self
                        .current_service
                        .as_ref()
                        .map_or(self.file_id, |(_, id)| id.as_str())
                        .to_owned();
                    self.add_edge(&owner, &ep_id, RelationshipKind::Exposes);
                }
            }
            return;
        }

        if kid == self.k.struct_definition
            || kid == self.k.union_definition
            || kid == self.k.enum_definition
            || kid == self.k.exception_definition
            || kid == self.k.typedef_definition
        {
            if let Some(name_node) = first_child_of_kind_id(node, self.k.identifier) {
                let name = node_text_trimmed(name_node, self.src);
                if !name.is_empty() {
                    let type_id = ids::type_id(self.file_path, name);
                    let (sl, el) = line_range(node);
                    let kind = if kid == self.k.enum_definition {
                        "enum"
                    } else if kid == self.k.union_definition {
                        "union"
                    } else if kid == self.k.exception_definition {
                        "exception"
                    } else if kid == self.k.typedef_definition {
                        "typedef"
                    } else {
                        "struct"
                    };
                    if self.seen_nodes.insert(type_id.clone()) {
                        self.pf.add_node(
                            ExtractedNode::new(&type_id, NodeKind::Type, name)
                                .with_path(self.file_path)
                                .with_file_path(self.file_path)
                                .with_language("thrift")
                                .with_symbol(name)
                                .with_line_range(sl, el)
                                .with_prop("type_kind", json!(kind)),
                        );
                    }
                    self.add_edge(self.file_id, &type_id, RelationshipKind::Contains);
                }
            }
            return;
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            self.visit(child);
        }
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
    fn parses_thrift_service_structs_and_includes() {
        let src = r#"
include "shared.thrift"

struct Order {
  1: string id,
  2: i64 total
}

service OrderService {
  Order getOrder(1: string id),
  void cancelOrder(1: string id)
}
"#;
        let ctx = ParseContext::new("idl/orders.thrift", src);
        let pf = ThriftParser.parse(&ctx).expect("Thrift parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Order"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderService"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "THRIFT /OrderService/getOrder"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "shared.thrift"));
    }
}
