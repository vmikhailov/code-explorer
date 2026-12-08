//! Tree-sitter GraphQL parser (`.graphql`, `.gql`, `.graphqls`).
//!
//! Extracts schema types (`type`, `interface`, `input`, `union`, `enum`, `scalar`),
//! `Query`/`Mutation`/`Subscription` root operations as `Endpoint` nodes, fields,
//! `implements` inheritance edges, executable operations (`query`/`mutation`/`subscription`),
//! and `fragment` definitions.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_kind, line_range,
    node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static GRAPHQL_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_graphql::LANGUAGE.into());

define_node_kinds! {
    struct GraphqlKinds {
        object_type_definition => "object_type_definition",
        object_type_extension => "object_type_extension",
        interface_type_definition => "interface_type_definition",
        interface_type_extension => "interface_type_extension",
        input_object_type_definition => "input_object_type_definition",
        input_object_type_extension => "input_object_type_extension",
        union_type_definition => "union_type_definition",
        union_type_extension => "union_type_extension",
        enum_type_definition => "enum_type_definition",
        enum_type_extension => "enum_type_extension",
        scalar_type_definition => "scalar_type_definition",
        scalar_type_extension => "scalar_type_extension",
        operation_definition => "operation_definition",
        fragment_definition => "fragment_definition",
        name => "name",
        implements_interfaces => "implements_interfaces",
        fields_definition => "fields_definition",
        field_definition => "field_definition",
        ty => "type",
        arguments_definition => "arguments_definition",
        input_fields_definition => "input_fields_definition",
        input_value_definition => "input_value_definition",
        union_member_types => "union_member_types",
        enum_values_definition => "enum_values_definition",
        enum_value_definition => "enum_value_definition",
        enum_value => "enum_value",
        operation_type => "operation_type",
        selection_set => "selection_set",
        selection => "selection",
        field => "field",
        fragment_name => "fragment_name",
        type_condition => "type_condition",
        named_type => "named_type",
    }
}

static GRAPHQL_KINDS: LazyLock<GraphqlKinds> =
    LazyLock::new(|| GraphqlKinds::from_language(&GRAPHQL_LANGUAGE));

const GRAPHQL_BUILTIN_SCALARS: &[&str] = &["Int", "Float", "String", "Boolean", "ID"];

/// Tree-sitter GraphQL parser (`.graphql`, `.gql`, `.graphqls`).
pub struct GraphqlParser;

impl LanguageParser for GraphqlParser {
    fn name(&self) -> &'static str {
        "graphql"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["graphql", "gql", "graphqls"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&GRAPHQL_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = GraphqlWalk {
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            seen_nodes: FxHashSet::default(),
            pf: &mut pf,
        };

        walk.visit(tree.root_node());
        Ok(pf)
    }
}

struct GraphqlWalk<'a, 'b> {
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    seen_nodes: FxHashSet<String>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> GraphqlWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn visit(&mut self, node: Node<'_>) {
        let k = &*GRAPHQL_KINDS;
        if is_kind(node, k.object_type_definition) || is_kind(node, k.object_type_extension) {
            self.handle_object_or_interface(node, "object");
            return;
        } else if is_kind(node, k.interface_type_definition)
            || is_kind(node, k.interface_type_extension)
        {
            self.handle_object_or_interface(node, "interface");
            return;
        } else if is_kind(node, k.input_object_type_definition)
            || is_kind(node, k.input_object_type_extension)
        {
            self.handle_input_type(node);
            return;
        } else if is_kind(node, k.union_type_definition) || is_kind(node, k.union_type_extension) {
            self.handle_union(node);
            return;
        } else if is_kind(node, k.enum_type_definition) || is_kind(node, k.enum_type_extension) {
            self.handle_enum(node);
            return;
        } else if is_kind(node, k.scalar_type_definition) || is_kind(node, k.scalar_type_extension)
        {
            self.handle_scalar(node);
            return;
        } else if is_kind(node, k.operation_definition) {
            self.handle_operation(node);
            return;
        } else if is_kind(node, k.fragment_definition) {
            self.handle_fragment(node);
            return;
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            self.visit(child);
        }
    }

    fn handle_object_or_interface(&mut self, node: Node<'_>, kind_label: &str) {
        let k = &*GRAPHQL_KINDS;
        let Some(name_node) = first_child_of_kind_id(node, k.name) else {
            return;
        };
        let type_name = node_text_trimmed(name_node, self.src);
        if type_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, type_name);

        let type_node = ExtractedNode::new(&type_id, NodeKind::Type, type_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("graphql")
            .with_symbol(type_name)
            .with_line_range(start, end)
            .with_prop("kind", json!(kind_label));

        if self.add_node_once(type_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &type_id,
                RelationshipKind::Contains,
            ));
        }

        // `implements InterfaceA & InterfaceB`
        if let Some(impls) = first_child_of_kind_id(node, k.implements_interfaces) {
            let mut names = Vec::new();
            collect_named_types(impls, self.src, &mut names);
            for iface in names {
                self.pf.add_unresolved(UnresolvedRef::new(
                    &type_id,
                    iface,
                    RelationshipKind::InheritsFrom,
                ));
            }
        }

        let root_op_method = match type_name {
            "Query" => Some("QUERY"),
            "Mutation" => Some("MUTATION"),
            "Subscription" => Some("SUBSCRIPTION"),
            _ => None,
        };

        if let Some(fields_def) = first_child_of_kind_id(node, k.fields_definition) {
            let mut cursor = fields_def.walk();
            for field in fields_def.named_children(&mut cursor) {
                if is_kind(field, k.field_definition) {
                    self.handle_field_def(field, &type_id, type_name, root_op_method);
                }
            }
        }
    }

    fn handle_field_def(
        &mut self,
        node: Node<'_>,
        owner_id: &str,
        owner_name: &str,
        root_op_method: Option<&str>,
    ) {
        let k = &*GRAPHQL_KINDS;
        let Some(name_node) = first_child_of_kind_id(node, k.name) else {
            return;
        };
        let field_name = node_text_trimmed(name_node, self.src);
        if field_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let full_name = format!("{owner_name}.{field_name}");

        let mut referenced_types = Vec::new();
        if let Some(ty) = first_child_of_kind_id(node, k.ty) {
            collect_named_types(ty, self.src, &mut referenced_types);
        }
        if let Some(args) = first_child_of_kind_id(node, k.arguments_definition) {
            collect_named_types(args, self.src, &mut referenced_types);
        }

        if let Some(method) = root_op_method {
            let fn_id = ids::function_id(self.file_path, &full_name);
            let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, field_name)
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("graphql")
                .with_symbol(&full_name)
                .with_line_range(start, end)
                .with_prop("kind", json!("graphql_resolver"))
                .with_prop("operation", json!(method));

            if self.add_node_once(fn_node) {
                self.pf.add_edge(ExtractedEdge::new(
                    owner_id,
                    &fn_id,
                    RelationshipKind::HasMethod,
                ));
            }

            let route = format!("/graphql/{owner_name}/{field_name}");
            let ep_id = ids::endpoint_id(self.project_name, method, &route);
            let ep_node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, &full_name)
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("graphql")
                .with_line_range(start, end)
                .with_prop("protocol", json!("graphql"))
                .with_prop("method", json!(method))
                .with_prop("route", json!(&route));

            if self.add_node_once(ep_node) {
                self.pf.add_edge(ExtractedEdge::new(
                    &fn_id,
                    &ep_id,
                    RelationshipKind::ExposesEndpoint,
                ));
            }

            for rt in &referenced_types {
                if !is_builtin_scalar(rt) {
                    self.pf.add_unresolved(UnresolvedRef::new(
                        &fn_id,
                        rt.as_str(),
                        RelationshipKind::UsesType,
                    ));
                }
            }
        } else {
            let member_id = ids::member_id(self.file_path, &full_name);
            let member_node = ExtractedNode::new(&member_id, NodeKind::Member, field_name)
                .with_path(self.file_path)
                .with_file_path(self.file_path)
                .with_language("graphql")
                .with_symbol(&full_name)
                .with_line_range(start, end)
                .with_prop("kind", json!("field"));

            if self.add_node_once(member_node) {
                self.pf.add_edge(ExtractedEdge::new(
                    owner_id,
                    &member_id,
                    RelationshipKind::HasMember,
                ));
            }

            for rt in &referenced_types {
                if !is_builtin_scalar(rt) {
                    self.pf.add_unresolved(UnresolvedRef::new(
                        owner_id,
                        rt.as_str(),
                        RelationshipKind::UsesType,
                    ));
                }
            }
        }
    }

    fn handle_input_type(&mut self, node: Node<'_>) {
        let k = &*GRAPHQL_KINDS;
        let Some(name_node) = first_child_of_kind_id(node, k.name) else {
            return;
        };
        let type_name = node_text_trimmed(name_node, self.src);
        if type_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, type_name);

        let type_node = ExtractedNode::new(&type_id, NodeKind::Type, type_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("graphql")
            .with_symbol(type_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("input"));

        if self.add_node_once(type_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &type_id,
                RelationshipKind::Contains,
            ));
        }

        if let Some(fields_def) = first_child_of_kind_id(node, k.input_fields_definition) {
            let mut cursor = fields_def.walk();
            for field in fields_def.named_children(&mut cursor) {
                if is_kind(field, k.input_value_definition) {
                    self.handle_field_def(field, &type_id, type_name, None);
                }
            }
        }
    }

    fn handle_union(&mut self, node: Node<'_>) {
        let k = &*GRAPHQL_KINDS;
        let Some(name_node) = first_child_of_kind_id(node, k.name) else {
            return;
        };
        let type_name = node_text_trimmed(name_node, self.src);
        if type_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, type_name);

        let type_node = ExtractedNode::new(&type_id, NodeKind::Type, type_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("graphql")
            .with_symbol(type_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("union"));

        if self.add_node_once(type_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &type_id,
                RelationshipKind::Contains,
            ));
        }

        if let Some(members) = first_child_of_kind_id(node, k.union_member_types) {
            let mut types = Vec::new();
            collect_named_types(members, self.src, &mut types);
            for t in types {
                if !is_builtin_scalar(&t) {
                    self.pf.add_unresolved(UnresolvedRef::new(
                        &type_id,
                        t,
                        RelationshipKind::UsesType,
                    ));
                }
            }
        }
    }

    fn handle_enum(&mut self, node: Node<'_>) {
        let k = &*GRAPHQL_KINDS;
        let Some(name_node) = first_child_of_kind_id(node, k.name) else {
            return;
        };
        let type_name = node_text_trimmed(name_node, self.src);
        if type_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, type_name);

        let type_node = ExtractedNode::new(&type_id, NodeKind::Type, type_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("graphql")
            .with_symbol(type_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("enum"));

        if self.add_node_once(type_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &type_id,
                RelationshipKind::Contains,
            ));
        }

        if let Some(vals) = first_child_of_kind_id(node, k.enum_values_definition) {
            let mut cursor = vals.walk();
            for val_def in vals.named_children(&mut cursor) {
                if is_kind(val_def, k.enum_value_definition)
                    && let Some(ev) = first_child_of_kind_id(val_def, k.enum_value)
                {
                    let val_name = node_text_trimmed(ev, self.src);
                    if !val_name.is_empty() {
                        let (vs, ve) = line_range(val_def);
                        let full = format!("{type_name}.{val_name}");
                        let val_id = ids::member_id(self.file_path, &full);
                        let val_node = ExtractedNode::new(&val_id, NodeKind::Member, val_name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("graphql")
                            .with_symbol(&full)
                            .with_line_range(vs, ve)
                            .with_prop("kind", json!("enum_value"));
                        if self.add_node_once(val_node) {
                            self.pf.add_edge(ExtractedEdge::new(
                                &type_id,
                                &val_id,
                                RelationshipKind::HasMember,
                            ));
                        }
                    }
                }
            }
        }
    }

    fn handle_scalar(&mut self, node: Node<'_>) {
        let Some(name_node) = first_child_of_kind_id(node, GRAPHQL_KINDS.name) else {
            return;
        };
        let type_name = node_text_trimmed(name_node, self.src);
        if type_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let type_id = ids::type_id(self.file_path, type_name);

        let type_node = ExtractedNode::new(&type_id, NodeKind::Type, type_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("graphql")
            .with_symbol(type_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("scalar"));

        if self.add_node_once(type_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &type_id,
                RelationshipKind::Contains,
            ));
        }
    }

    fn handle_operation(&mut self, node: Node<'_>) {
        let k = &*GRAPHQL_KINDS;
        let op_type = first_child_of_kind_id(node, k.operation_type)
            .map(|n| node_text_trimmed(n, self.src))
            .unwrap_or("query");
        let (start, end) = line_range(node);
        let op_name = first_child_of_kind_id(node, k.name)
            .map(|n| node_text_trimmed(n, self.src).to_owned())
            .unwrap_or_else(|| format!("anonymous_{op_type}_L{start}"));
        let fn_id = ids::function_id(self.file_path, &op_name);

        let fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, &op_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("graphql")
            .with_symbol(&op_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("graphql_operation"))
            .with_prop("operation", json!(op_type.to_ascii_uppercase()));

        if self.add_node_once(fn_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &fn_id,
                RelationshipKind::Contains,
            ));
        }

        // Link root selection fields as `Calls` to Query/Mutation/Subscription resolvers.
        let root_type = match op_type {
            "mutation" => "Mutation",
            "subscription" => "Subscription",
            _ => "Query",
        };
        if let Some(sel_set) = first_child_of_kind_id(node, k.selection_set) {
            let mut cursor = sel_set.walk();
            for sel in sel_set.named_children(&mut cursor) {
                if is_kind(sel, k.selection)
                    && let Some(field) = first_child_of_kind_id(sel, k.field)
                    && let Some(fname) = first_child_of_kind_id(field, k.name)
                {
                    let target = format!("{root_type}.{}", node_text_trimmed(fname, self.src));
                    self.pf.add_unresolved(UnresolvedRef::new(
                        &fn_id,
                        target,
                        RelationshipKind::Calls,
                    ));
                }
            }
        }
    }

    fn handle_fragment(&mut self, node: Node<'_>) {
        let k = &*GRAPHQL_KINDS;
        let Some(fname_node) = first_child_of_kind_id(node, k.fragment_name) else {
            return;
        };
        let frag_name = node_text_trimmed(fname_node, self.src);
        if frag_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let frag_id = ids::type_id(self.file_path, frag_name);

        let frag_node = ExtractedNode::new(&frag_id, NodeKind::Type, frag_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("graphql")
            .with_symbol(frag_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("fragment"));

        if self.add_node_once(frag_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &frag_id,
                RelationshipKind::Contains,
            ));
        }

        if let Some(cond) = first_child_of_kind_id(node, k.type_condition) {
            let mut types = Vec::new();
            collect_named_types(cond, self.src, &mut types);
            for t in types {
                self.pf.add_unresolved(UnresolvedRef::new(
                    &frag_id,
                    t,
                    RelationshipKind::UsesType,
                ));
            }
        }
    }
}

fn collect_named_types(node: Node<'_>, src: &str, out: &mut Vec<String>) {
    if is_kind(node, GRAPHQL_KINDS.named_type) {
        let t = node_text_trimmed(node, src);
        if !t.is_empty() {
            out.push(t.to_owned());
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_named_types(child, src, out);
    }
}

fn is_builtin_scalar(name: &str) -> bool {
    GRAPHQL_BUILTIN_SCALARS.contains(&name)
}
