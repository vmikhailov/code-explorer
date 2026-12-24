//! Pure UAST parser for OpenAPI 3.x, Swagger 2.0, and AsyncAPI 2.x/3.x specifications
//! (YAML or JSON).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{
    FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_tag_ann, yaml_path};

pub const ID: ParserId = ParserId("openapi");

const HTTP_METHODS: &[&str] = &[
    "get", "post", "put", "patch", "delete", "head", "options", "trace",
];

/// Pure-Rust UAST parser for OpenAPI / Swagger / AsyncAPI specs.
#[derive(Debug, Default, Clone, Copy)]
pub struct OpenApiParser;

impl FileParser for OpenApiParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
    }

    #[inline]
    fn path_matcher_extensions(&self) -> &'static [&'static str] {
        &["yaml", "yml", "json"]
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_openapi_path(rel_path)
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::CONTRACT_SPEC
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(build_openapi_uast(ctx.source))
    }
}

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
                let Some(route_path) = path_key.as_str() else {
                    continue;
                };
                let (_, path_span) = li.find_slice(source, route_path, 0);
                let hint = path_span.start_byte as usize;

                if let Some(ops) = path_val.as_mapping() {
                    for (method_key, op_val) in ops {
                        let Some(method) = method_key.as_str() else {
                            continue;
                        };
                        let lower_m = method.to_ascii_lowercase();
                        if !HTTP_METHODS.contains(&lower_m.as_str()) {
                            continue;
                        }
                        let upper_m = method.to_ascii_uppercase();
                        let op_id = op_val.get("operationId").and_then(Value::as_str);
                        let (fn_slice, fn_span) = if let Some(oid) = op_id {
                            li.find_slice(source, oid, hint)
                        } else {
                            li.find_slice(source, method, hint)
                        };

                        let mut anns = vec![make_tag_ann(
                            &mut arena,
                            path_span,
                            "openapi:op",
                            &[&upper_m, route_path, op_id.unwrap_or("")],
                        )];

                        let mut refs = Vec::new();
                        collect_refs(op_val, &mut refs);
                        for r in refs {
                            if let Some(sname) = schema_name_from_ref(r) {
                                anns.push(make_tag_ann(
                                    &mut arena,
                                    fn_span,
                                    "openapi:ref",
                                    &[sname],
                                ));
                            }
                        }

                        let annotations = arena.push_children(&anns);
                        let fid = arena.alloc(
                            fn_span,
                            NodePayload::FunctionDeclaration {
                                kind: FunctionSyntaxKind::Function,
                                name: fn_slice,
                                receiver_type: SourceSlice::EMPTY,
                                modifiers: SyntaxModifiers::PUBLIC,
                                annotations,
                                parameters: NodeRange::EMPTY,
                                return_type: None,
                                body: None,
                            },
                        );
                        arena.set_parents(annotations, fid);
                        inner_children.push(fid);
                    }
                }
            }
        }

        // 2. AsyncAPI `channels:` -> FunctionDeclaration per channel
        if let Some(channels) = doc.get("channels").and_then(Value::as_mapping) {
            for (ch_key, _) in channels {
                let Some(ch_name) = ch_key.as_str() else {
                    continue;
                };
                let (ch_slice, ch_span) = li.find_slice(source, ch_name, 0);
                let ann = make_tag_ann(&mut arena, ch_span, "openapi:channel", &[ch_name]);
                let annotations = arena.push_children(&[ann]);
                let fid = arena.alloc(
                    ch_span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: ch_slice,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                );
                arena.set_parents(annotations, fid);
                inner_children.push(fid);
            }
        }

        // 3. Schemas (`components.schemas` or Swagger 2 `definitions`) -> TypeDeclaration
        let schemas = yaml_path(&doc, &["components", "schemas"])
            .or_else(|| doc.get("definitions"))
            .and_then(Value::as_mapping);
        if let Some(schemas) = schemas {
            for (schema_key, schema_val) in schemas {
                let Some(sname) = schema_key.as_str() else {
                    continue;
                };
                let (s_slice, s_span) = li.find_slice(source, sname, 0);
                let hint = s_span.start_byte as usize;

                let mut anns = vec![make_tag_ann(&mut arena, s_span, "openapi:schema", &[])];
                let mut refs = Vec::new();
                collect_refs(schema_val, &mut refs);
                for r in refs {
                    if let Some(target) = schema_name_from_ref(r)
                        && target != sname
                    {
                        anns.push(make_tag_ann(&mut arena, s_span, "openapi:ref", &[target]));
                    }
                }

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
                let annotations = arena.push_children(&anns);
                let mem_range = arena.push_children(&members);
                let tid = arena.alloc(
                    s_span,
                    NodePayload::TypeDeclaration {
                        kind: TypeSyntaxKind::Interface,
                        name: s_slice,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations,
                        base_types: NodeRange::EMPTY,
                        members: mem_range,
                    },
                );
                arena.set_parents(annotations, tid);
                arena.set_parents(mem_range, tid);
                inner_children.push(tid);
            }
        }

        if let Some(title) = yaml_path(&doc, &["info", "title"]).and_then(Value::as_str) {
            let (t_slice, t_span) = li.find_slice(source, title, 0);
            let kids = arena.push_children(&inner_children);
            let ns = arena.alloc(
                t_span,
                NodePayload::NamespaceDeclaration {
                    name: t_slice,
                    modifiers: SyntaxModifiers::NONE,
                    is_file_scoped: true,
                    children: kids,
                },
            );
            arena.set_parents(kids, ns);
            let doc_range = arena.push_children(&[ns]);
            let root = arena.alloc(li.full_span(), NodePayload::Document { children: doc_range });
            arena.set_parents(doc_range, root);
            arena.root = Some(root);
            return (arena, root);
        }
    }

    let doc_range = arena.push_children(&inner_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: doc_range });
    arena.set_parents(doc_range, root);
    arena.root = Some(root);
    (arena, root)
}
