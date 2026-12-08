//! Pure-Rust UAST parser for OpenAPI 3.x, Swagger 2.0, and AsyncAPI 2.x/3.x specifications
//! (YAML or JSON).
//!
//! Emits native [`ce_uast::UastArena`] trees (`NamespaceDeclaration` for API title,
//! `FunctionDeclaration` per HTTP operation with `Annotation` for path/verb, `TypeDeclaration`
//! per schema with `MemberDeclaration` for properties) and graph `Endpoint` / `Topic` / `Type`
//! nodes with normalized HTTP routes.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, normalize_http_route, ExtractedEdge, ExtractedNode, LanguageParser,
    ParseContext, ParseResult, ParsedFile, UnresolvedRef,
};
use ce_uast::{
    FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use serde_yaml::Value;

use crate::uast_util::{yaml_path, LineIndex};

/// Pure-Rust UAST parser for OpenAPI / Swagger / AsyncAPI specs.
#[derive(Debug, Default, Clone, Copy)]
pub struct OpenApiParser;

const HTTP_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "trace",
];

fn is_openapi_path(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    if !(fname.ends_with(".yaml") || fname.ends_with(".yml") || fname.ends_with(".json")) {
        return false;
    }
    fname.contains("openapi")
        || fname.contains("swagger")
        || fname.contains("asyncapi")
        || lower.contains("/openapi/")
        || lower.contains("/swagger/")
        || lower.contains("/asyncapi/")
}

fn parse_spec_doc(source: &str) -> Option<Value> {
    let val: Value = serde_yaml::from_str(source).ok()?;
    if val.get("openapi").is_some()
        || val.get("swagger").is_some()
        || val.get("asyncapi").is_some()
    {
        Some(val)
    } else {
        None
    }
}

fn collect_refs<'a>(val: &'a Value, out: &mut Vec<&'a str>) {
    match val {
        Value::Mapping(map) => {
            for (k, v) in map {
                if k.as_str() == Some("$ref") {
                    if let Some(s) = v.as_str() {
                        out.push(s);
                    }
                } else {
                    collect_refs(v, out);
                }
            }
        }
        Value::Sequence(seq) => {
            for item in seq {
                collect_refs(item, out);
            }
        }
        _ => {}
    }
}

fn schema_name_from_ref(ref_str: &str) -> Option<&str> {
    ref_str.rsplit('/').next().filter(|s| !s.is_empty())
}

fn build_openapi_uast(source: &str) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let mut arena = UastArena::with_capacity(128);
    let mut inner_children = Vec::new();

    if let Some(doc) = parse_spec_doc(source) {
        // 1. OpenAPI / Swagger `paths:` -> FunctionDeclaration per operation
        if let Some(paths) = doc.get("paths").and_then(Value::as_mapping) {
            for (path_key, path_val) in paths {
                let Some(route_path) = path_key.as_str() else { continue };
                let (path_slice, path_span) = li.find_slice(source, route_path, 0);
                let hint = path_span.start_byte as usize;

                if let Some(ops) = path_val.as_mapping() {
                    for (method_key, op_val) in ops {
                        let Some(method) = method_key.as_str() else { continue };
                        let lower_m = method.to_ascii_lowercase();
                        if !HTTP_METHODS.contains(&lower_m.as_str()) {
                            continue;
                        }
                        let op_id = op_val.get("operationId").and_then(Value::as_str);
                        let (fn_slice, fn_span) = if let Some(oid) = op_id {
                            li.find_slice(source, oid, hint)
                        } else {
                            li.find_slice(source, method, hint)
                        };
                        let ann = arena.alloc(
                            path_span,
                            NodePayload::Annotation {
                                name: path_slice,
                                arguments: NodeRange::EMPTY,
                            },
                        );
                        let anns = arena.push_children(&[ann]);
                        inner_children.push(arena.alloc(
                            fn_span,
                            NodePayload::FunctionDeclaration {
                                kind: FunctionSyntaxKind::Function,
                                name: fn_slice,
                                receiver_type: SourceSlice::EMPTY,
                                modifiers: SyntaxModifiers::PUBLIC,
                                annotations: anns,
                                parameters: NodeRange::EMPTY,
                                return_type: None,
                                body: None,
                            },
                        ));
                    }
                }
            }
        }

        // 2. AsyncAPI `channels:` -> FunctionDeclaration per channel
        if let Some(channels) = doc.get("channels").and_then(Value::as_mapping) {
            for (ch_key, _) in channels {
                let Some(ch_name) = ch_key.as_str() else { continue };
                let (ch_slice, ch_span) = li.find_slice(source, ch_name, 0);
                inner_children.push(arena.alloc(
                    ch_span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: ch_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                ));
            }
        }

        // 3. Schemas (`components.schemas` or Swagger 2 `definitions`) -> TypeDeclaration
        let schemas = yaml_path(&doc, &["components", "schemas"])
            .or_else(|| doc.get("definitions"))
            .and_then(Value::as_mapping);
        if let Some(schemas) = schemas {
            for (schema_key, schema_val) in schemas {
                let Some(sname) = schema_key.as_str() else { continue };
                let (s_slice, s_span) = li.find_slice(source, sname, 0);
                let hint = s_span.start_byte as usize;

                let mut members = Vec::new();
                if let Some(props) = schema_val.get("properties").and_then(Value::as_mapping) {
                    for (pk, _) in props {
                        if let Some(pname) = pk.as_str() {
                            let (p_slice, p_span) = li.find_slice(source, pname, hint);
                            members.push(arena.alloc(
                                p_span,
                                NodePayload::MemberDeclaration {
                                    kind: MemberSyntaxKind::Property,
                                    name: p_slice,
                                    modifiers: SyntaxModifiers::PUBLIC,
                                    type_ref: None,
                                    initializer: None,
                                    annotations: NodeRange::EMPTY,
                                },
                            ));
                        }
                    }
                }
                let mem_range = arena.push_children(&members);
                inner_children.push(arena.alloc(
                    s_span,
                    NodePayload::TypeDeclaration {
                        kind: TypeSyntaxKind::Interface,
                        name: s_slice,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        base_types: NodeRange::EMPTY,
                        members: mem_range,
                    },
                ));
            }
        }

        if let Some(title) = yaml_path(&doc, &["info", "title"]).and_then(Value::as_str) {
            let (t_slice, t_span) = li.find_slice(source, title, 0);
            let kids = arena.push_children(&inner_children);
            let ns = arena.alloc(
                t_span,
                NodePayload::NamespaceDeclaration {
                    name: t_slice,
                    modifiers: ce_parsers_shared::ce_uast::SyntaxModifiers::NONE,
                    is_file_scoped: true,
                    children: kids,
                },
            );
            let doc_range = arena.push_children(&[ns]);
            let root = arena.alloc(li.full_span(), NodePayload::Document { children: doc_range });
            return (arena, root);
        }
    }

    let doc_range = arena.push_children(&inner_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: doc_range });
    (arena, root)
}

impl LanguageParser for OpenApiParser {
    #[inline]
    fn name(&self) -> &'static str {
        "openapi"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    #[inline]
    fn has_path_matcher(&self) -> bool {
        true
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_openapi_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> Option<(UastArena, NodeId)> {
        Some(build_openapi_uast(ctx.source))
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let file_id = ctx.file_id();
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let Some(doc) = parse_spec_doc(ctx.source) else {
            return Ok(pf);
        };

        // 1. HTTP Endpoints
        if let Some(paths) = doc.get("paths").and_then(Value::as_mapping) {
            for (path_key, path_val) in paths {
                let Some(route_path) = path_key.as_str() else { continue };
                let normalized = normalize_http_route("", route_path);
                if let Some(ops) = path_val.as_mapping() {
                    for (method_key, op_val) in ops {
                        let Some(method) = method_key.as_str() else { continue };
                        let upper = method.to_ascii_uppercase();
                        if !HTTP_METHODS.contains(&method.to_ascii_lowercase().as_str()) {
                            continue;
                        }
                        let ep_name = format!("{upper} {normalized}");
                        let ep_id = ids::endpoint_id("", &upper, &normalized);
                        let mut node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, &ep_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("openapi")
                            .with_prop("http_method", upper.as_str())
                            .with_prop("method", upper.as_str())
                            .with_prop("route", normalized.as_str())
                            .with_prop("spec_contract", true);
                        if let Some(oid) = op_val.get("operationId").and_then(Value::as_str) {
                            node = node.with_prop("operation_id", oid);
                        }
                        pf.add_node(node);
                        pf.add_edge(ExtractedEdge::new(&file_id, &ep_id, RelationshipKind::Exposes));

                        let mut refs = Vec::new();
                        collect_refs(op_val, &mut refs);
                        for r in refs {
                            if let Some(sname) = schema_name_from_ref(r) {
                                pf.add_unresolved(UnresolvedRef::new(
                                    &ep_id,
                                    sname,
                                    RelationshipKind::UsesType,
                                ));
                            }
                        }
                    }
                }
            }
        }

        // 2. AsyncAPI Channels -> Topic nodes
        if let Some(channels) = doc.get("channels").and_then(Value::as_mapping) {
            for (ch_key, _) in channels {
                let Some(ch_name) = ch_key.as_str() else { continue };
                let tid = ids::topic_id("asyncapi", ch_name);
                pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Topic, ch_name)
                        .with_file_path(ctx.file_path)
                        .with_language("openapi")
                        .with_prop("spec_contract", true),
                );
                pf.add_edge(ExtractedEdge::new(&file_id, &tid, RelationshipKind::Contains));
            }
        }

        // 3. Schemas -> Type nodes
        let schemas = yaml_path(&doc, &["components", "schemas"])
            .or_else(|| doc.get("definitions"))
            .and_then(Value::as_mapping);
        if let Some(schemas) = schemas {
            for (schema_key, schema_val) in schemas {
                let Some(sname) = schema_key.as_str() else { continue };
                let tid = ids::type_id(ctx.file_path, sname);
                pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Type, sname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("openapi")
                        .with_prop("type_kind", "schema"),
                );
                pf.add_edge(ExtractedEdge::new(&file_id, &tid, RelationshipKind::Contains));

                let mut refs = Vec::new();
                collect_refs(schema_val, &mut refs);
                for r in refs {
                    if let Some(target) = schema_name_from_ref(r)
                        && target != sname
                    {
                        pf.add_unresolved(UnresolvedRef::new(
                            &tid,
                            target,
                            RelationshipKind::UsesType,
                        ));
                    }
                }
            }
        }

        Ok(pf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::SyntaxKind;

    #[test]
    fn openapi_yaml_emits_uast_endpoints_and_schemas() {
        let src = r#"openapi: 3.0.3
info:
  title: Orders API
  version: 1.0.0
paths:
  /v1/orders/{id}:
    get:
      operationId: getOrder
      responses:
        '200':
          content:
            application/json:
              schema:
                $ref: '#/components/schemas/OrderDto'
components:
  schemas:
    OrderDto:
      type: object
      properties:
        id:
          type: string
        total:
          type: number
"#;
        let ctx = ParseContext::new("api/openapi.yaml", src).with_project("ws:p:orders:", "orders");
        let parser = OpenApiParser;
        assert!(parser.matches_path("api/openapi.yaml"));

        let (arena, root) = parser.parse_to_uast(&ctx).expect("OpenAPI UAST");
        assert_eq!(arena.get(root).expect("root").syntax_kind(), SyntaxKind::Document);
        assert!(arena.nodes.iter().any(|n| matches!(
            n.payload,
            NodePayload::FunctionDeclaration { name, .. } if name.as_str(src) == "getOrder"
        )));
        assert!(arena.nodes.iter().any(|n| matches!(
            n.payload,
            NodePayload::TypeDeclaration { name, .. } if name.as_str(src) == "OrderDto"
        )));

        let pf = parser.parse(&ctx).expect("OpenAPI parse");
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name.contains("GET")));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderDto"));
        assert!(pf.unresolved_refs.iter().any(|r| r.target_name == "OrderDto" && r.kind == RelationshipKind::UsesType));
    }
}
