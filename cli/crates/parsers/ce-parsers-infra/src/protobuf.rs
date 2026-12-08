//! Tree-sitter Protobuf (proto2 / proto3) parser (`.proto`).
//!
//! Extracts gRPC `service` definitions, `rpc` endpoints, `message` types (including nested
//! messages), `enum` definitions, fields, `package` namespaces, and `import` dependencies.

use std::sync::LazyLock;

use ce_parsers_shared::{
    define_node_kinds, extract_file_node, first_child_of_kind_id, ids, is_kind, line_range,
    node_text_trimmed, parse_tree, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind,
    ParseContext, ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static PROTO_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_proto::LANGUAGE.into());

define_node_kinds! {
    struct ProtoKinds {
        package => "package",
        full_ident => "full_ident",
        import => "import",
        service => "service",
        message => "message",
        enum_def => "enum",
        string => "string",
        service_name => "service_name",
        rpc => "rpc",
        rpc_name => "rpc_name",
        message_or_enum_type => "message_or_enum_type",
        message_name => "message_name",
        message_body => "message_body",
        field => "field",
        map_field => "map_field",
        oneof => "oneof",
        oneof_field => "oneof_field",
        identifier => "identifier",
        ty => "type",
        enum_name => "enum_name",
        enum_body => "enum_body",
        enum_field => "enum_field",
    }
}

static PROTO_KINDS: LazyLock<ProtoKinds> = LazyLock::new(|| ProtoKinds::from_language(&PROTO_LANGUAGE));

const PROTO_SCALAR_TYPES: &[&str] = &[
    "double", "float", "int32", "int64", "uint32", "uint64", "sint32", "sint64", "fixed32",
    "fixed64", "sfixed32", "sfixed64", "bool", "string", "bytes",
];

/// Tree-sitter Protobuf parser (`.proto`).
pub struct ProtobufParser;

impl LanguageParser for ProtobufParser {
    fn name(&self) -> &'static str {
        "protobuf"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["proto"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&PROTO_LANGUAGE, ctx.source, self.name())?;
        let file_id = ctx.file_id();
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk = ProtoWalk {
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src: ctx.source,
            package_name: None,
            seen_nodes: FxHashSet::default(),
            pf: &mut pf,
        };

        // First pass: capture top-level `package` declaration so all symbols are qualified.
        let root = tree.root_node();
        let k = &*PROTO_KINDS;
        let mut cursor = root.walk();
        for child in root.named_children(&mut cursor) {
            if is_kind(child, k.package)
                && let Some(ident) = first_child_of_kind_id(child, k.full_ident)
            {
                let pkg = node_text_trimmed(ident, ctx.source);
                if !pkg.is_empty() {
                    walk.package_name = Some(pkg.to_owned());
                }
            }
        }

        walk.visit_children(root, None);
        Ok(pf)
    }
}

struct ProtoWalk<'a, 'b> {
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    package_name: Option<String>,
    seen_nodes: FxHashSet<String>,
    pf: &'b mut ParsedFile,
}

impl<'a, 'b> ProtoWalk<'a, 'b> {
    fn add_node_once(&mut self, node: ExtractedNode) -> bool {
        if self.seen_nodes.insert(node.id.clone()) {
            self.pf.add_node(node);
            true
        } else {
            false
        }
    }

    fn qualify(&self, parent_prefix: Option<&str>, name: &str) -> String {
        match (self.package_name.as_deref(), parent_prefix) {
            (_, Some(prefix)) if !prefix.is_empty() => format!("{prefix}.{name}"),
            (Some(pkg), None) if !pkg.is_empty() => format!("{pkg}.{name}"),
            _ => name.to_owned(),
        }
    }

    fn visit_children(&mut self, parent: Node<'_>, scope_prefix: Option<&str>) {
        let k = &*PROTO_KINDS;
        let mut cursor = parent.walk();
        for child in parent.named_children(&mut cursor) {
            if is_kind(child, k.import) {
                self.handle_import(child);
            } else if is_kind(child, k.service) {
                self.handle_service(child);
            } else if is_kind(child, k.message) {
                self.handle_message(child, scope_prefix, None);
            } else if is_kind(child, k.enum_def) {
                self.handle_enum(child, scope_prefix, None);
            }
        }
    }

    fn handle_import(&mut self, node: Node<'_>) {
        let raw = first_child_of_kind_id(node, PROTO_KINDS.string)
            .map(|n| unquote(node_text_trimmed(n, self.src)))
            .unwrap_or("");
        if !raw.is_empty() {
            self.pf.add_unresolved(UnresolvedRef::new(
                self.file_id,
                raw,
                RelationshipKind::DependsOn,
            ));
        }
    }

    fn handle_service(&mut self, node: Node<'_>) {
        let k = &*PROTO_KINDS;
        let Some(name_node) = first_child_of_kind_id(node, k.service_name) else {
            return;
        };
        let name = node_text_trimmed(name_node, self.src);
        if name.is_empty() {
            return;
        }
        let qualified = self.qualify(None, name);
        let (start, end) = line_range(node);
        let svc_id = ids::type_id(self.file_path, &qualified);

        let svc_node = ExtractedNode::new(&svc_id, NodeKind::Type, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("protobuf")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("kind", json!("grpc_service"));

        if self.add_node_once(svc_node) {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &svc_id,
                RelationshipKind::Contains,
            ));
        }

        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if is_kind(child, k.rpc) {
                self.handle_rpc(child, &svc_id, &qualified);
            }
        }
    }

    fn handle_rpc(&mut self, node: Node<'_>, svc_id: &str, svc_qualified: &str) {
        let k = &*PROTO_KINDS;
        let Some(name_node) = first_child_of_kind_id(node, k.rpc_name) else {
            return;
        };
        let rpc_name = node_text_trimmed(name_node, self.src);
        if rpc_name.is_empty() {
            return;
        }
        let (start, end) = line_range(node);
        let full_rpc = format!("{svc_qualified}.{rpc_name}");
        let fn_id = ids::function_id(self.file_path, &full_rpc);

        let mut msg_types = Vec::new();
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if is_kind(child, k.message_or_enum_type) {
                let t = node_text_trimmed(child, self.src);
                if !t.is_empty() {
                    msg_types.push(t.to_owned());
                }
            }
        }

        let mut fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, rpc_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("protobuf")
            .with_symbol(&full_rpc)
            .with_line_range(start, end)
            .with_prop("kind", json!("grpc_rpc"));

        if let Some(req) = msg_types.first() {
            fn_node = fn_node.with_prop("request_type", json!(req));
        }
        if let Some(resp) = msg_types.get(1) {
            fn_node = fn_node.with_prop("response_type", json!(resp));
        }

        if self.add_node_once(fn_node) {
            self.pf.add_edge(ExtractedEdge::new(
                svc_id,
                &fn_id,
                RelationshipKind::HasMethod,
            ));
        }

        // Emit gRPC Endpoint node (`/<pkg>.<Service>/<Rpc>`).
        let route = format!("/{svc_qualified}/{rpc_name}");
        let ep_id = ids::endpoint_id(self.project_name, "GRPC", &route);
        let ep_node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, &route)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("protobuf")
            .with_line_range(start, end)
            .with_prop("protocol", json!("grpc"))
            .with_prop("method", json!("GRPC"))
            .with_prop("route", json!(&route));

        if self.add_node_once(ep_node) {
            self.pf.add_edge(ExtractedEdge::new(
                &fn_id,
                &ep_id,
                RelationshipKind::ExposesEndpoint,
            ));
        }

        for msg_type in &msg_types {
            self.pf.add_unresolved(UnresolvedRef::new(
                &fn_id,
                msg_type.as_str(),
                RelationshipKind::UsesType,
            ));
        }
    }

    fn handle_message(
        &mut self,
        node: Node<'_>,
        scope_prefix: Option<&str>,
        parent_id: Option<&str>,
    ) {
        let k = &*PROTO_KINDS;
        let Some(name_node) = first_child_of_kind_id(node, k.message_name) else {
            return;
        };
        let name = node_text_trimmed(name_node, self.src);
        if name.is_empty() {
            return;
        }
        let qualified = self.qualify(scope_prefix, name);
        let (start, end) = line_range(node);
        let msg_id = ids::symbol_id(self.file_path, NodeKind::Type, &qualified);

        let msg_node = ExtractedNode::new(&msg_id, NodeKind::Type, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("protobuf")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("type_kind", json!("message"))
            .with_prop("kind", json!("protobuf_message"));

        if self.add_node_once(msg_node) {
            let owner = parent_id.unwrap_or(self.file_id);
            self.pf
                .add_edge(ExtractedEdge::new(owner, &msg_id, RelationshipKind::Contains));
        }

        if let Some(body) = first_child_of_kind_id(node, k.message_body) {
            let mut cursor = body.walk();
            for child in body.named_children(&mut cursor) {
                if is_kind(child, k.field) || is_kind(child, k.map_field) {
                    self.handle_field(child, &msg_id, &qualified);
                } else if is_kind(child, k.oneof) {
                    let mut oc = child.walk();
                    for sub in child.named_children(&mut oc) {
                        if is_kind(sub, k.oneof_field) {
                            self.handle_field(sub, &msg_id, &qualified);
                        }
                    }
                } else if is_kind(child, k.message) {
                    self.handle_message(child, Some(&qualified), Some(&msg_id));
                } else if is_kind(child, k.enum_def) {
                    self.handle_enum(child, Some(&qualified), Some(&msg_id));
                }
            }
        }
    }

    fn handle_field(&mut self, node: Node<'_>, owner_id: &str, owner_qualified: &str) {
        let k = &*PROTO_KINDS;
        let field_name = first_child_of_kind_id(node, k.identifier)
            .map(|n| node_text_trimmed(n, self.src))
            .unwrap_or("");
        if field_name.is_empty() {
            return;
        }
        let field_type = first_child_of_kind_id(node, k.ty)
            .map(|n| node_text_trimmed(n, self.src))
            .unwrap_or("");

        let (start, end) = line_range(node);
        let full_name = format!("{owner_qualified}.{field_name}");
        let member_id = ids::member_id(self.file_path, &full_name);

        let mut member_node = ExtractedNode::new(&member_id, NodeKind::Member, field_name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("protobuf")
            .with_symbol(&full_name)
            .with_line_range(start, end)
            .with_prop("kind", json!("field"));

        if !field_type.is_empty() {
            member_node = member_node.with_prop("type", json!(field_type));
        }

        if self.add_node_once(member_node) {
            self.pf.add_edge(ExtractedEdge::new(
                owner_id,
                &member_id,
                RelationshipKind::HasMember,
            ));
        }

        if !field_type.is_empty() && !is_proto_scalar(field_type) {
            self.pf.add_unresolved(UnresolvedRef::new(
                owner_id,
                field_type,
                RelationshipKind::UsesType,
            ));
        }
    }

    fn handle_enum(
        &mut self,
        node: Node<'_>,
        scope_prefix: Option<&str>,
        parent_id: Option<&str>,
    ) {
        let k = &*PROTO_KINDS;
        let Some(name_node) = first_child_of_kind_id(node, k.enum_name) else {
            return;
        };
        let name = node_text_trimmed(name_node, self.src);
        if name.is_empty() {
            return;
        }
        let qualified = self.qualify(scope_prefix, name);
        let (start, end) = line_range(node);
        let enum_id = ids::type_id(self.file_path, &qualified);

        let enum_node = ExtractedNode::new(&enum_id, NodeKind::Type, name)
            .with_path(self.file_path)
            .with_file_path(self.file_path)
            .with_language("protobuf")
            .with_symbol(&qualified)
            .with_line_range(start, end)
            .with_prop("kind", json!("enum"));

        if self.add_node_once(enum_node) {
            let owner = parent_id.unwrap_or(self.file_id);
            self.pf
                .add_edge(ExtractedEdge::new(owner, &enum_id, RelationshipKind::Contains));
        }

        if let Some(body) = first_child_of_kind_id(node, k.enum_body) {
            let mut cursor = body.walk();
            for child in body.named_children(&mut cursor) {
                if is_kind(child, k.enum_field)
                    && let Some(ident) = first_child_of_kind_id(child, k.identifier)
                {
                    let val_name = node_text_trimmed(ident, self.src);
                    if !val_name.is_empty() {
                        let (vs, ve) = line_range(child);
                        let full_val = format!("{qualified}.{val_name}");
                        let val_id = ids::member_id(self.file_path, &full_val);
                        let val_node = ExtractedNode::new(&val_id, NodeKind::Member, val_name)
                            .with_path(self.file_path)
                            .with_file_path(self.file_path)
                            .with_language("protobuf")
                            .with_symbol(&full_val)
                            .with_line_range(vs, ve)
                            .with_prop("kind", json!("enum_value"));
                        if self.add_node_once(val_node) {
                            self.pf.add_edge(ExtractedEdge::new(
                                &enum_id,
                                &val_id,
                                RelationshipKind::HasMember,
                            ));
                        }
                    }
                }
            }
        }
    }
}

fn is_proto_scalar(t: &str) -> bool {
    PROTO_SCALAR_TYPES.contains(&t)
}

fn unquote(s: &str) -> &str {
    s.trim().trim_matches(|c| c == '"' || c == '\'')
}
