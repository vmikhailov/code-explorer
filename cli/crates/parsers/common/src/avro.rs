//! Pure UAST Apache Avro parser (`.avsc` schemas, `.avpr` protocols, `.avdl` IDL)
//! (`ce-parser-common`, zero `std::fs`, zero `ce-ontology`).
//!
//! Lowers:
//! - JSON schemas (`.avsc`) and protocols (`.avpr`): `record`, `error`, `enum`, `fixed`
//!   (`TypeDeclaration` + `MemberDeclaration` fields + `TypeReference` links) and protocol
//!   `messages` (`TypeDeclaration` + `FunctionDeclaration` with `avro:protocol` / `avro:message`).
//! - Avro IDL (`.avdl`): `@namespace(...)`, `import idl|schema|protocol "..."`,
//!   `protocol`, `record`, `error`, `enum`, `fixed`, fields, and RPC message signatures.

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    line_span, subslice_offset,
};
use ce_uast::{
    FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};
use serde_json::Value;

pub const ID: ParserId = ParserId("avro");

/// Pure-Rust UAST parser for Apache Avro schemas (`.avsc`), protocols (`.avpr`), and IDL (`.avdl`).
#[derive(Debug, Default, Clone, Copy)]
pub struct AvroParser;

impl FileParser for AvroParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["avsc", "avpr", "avdl"]
    }

    #[inline]
    fn extraction_policy(&self, _ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        ExtractionPolicy::CONTRACT_SPEC
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let ext = ctx
            .file_name()
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "avdl" {
            Ok(parse_avdl_to_uast(ctx.source))
        } else {
            Ok(parse_avsc_avpr_to_uast(ctx.source))
        }
    }
}

fn make_tag_ann(arena: &mut UastArena, span: TextSpan, tag: &str, args: &[&str]) -> NodeId {
    let mut arg_ids = Vec::with_capacity(args.len());
    for &a in args {
        let s = arena.intern_str(a);
        arg_ids.push(arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: s,
            },
        ));
    }
    let arguments = arena.push_children(&arg_ids);
    let name = arena.intern_str(tag);
    let ann = arena.alloc(span, NodePayload::Annotation { name, arguments });
    arena.set_parents(arguments, ann);
    ann
}

fn is_avro_primitive(ty: &str) -> bool {
    matches!(
        ty,
        "null" | "boolean" | "int" | "long" | "float" | "double" | "bytes" | "string" | "void"
    )
}

fn find_json_key_span(source: &str, needle: &str, hint: usize) -> TextSpan {
    let quoted = format!("\"{needle}\"");
    let start = source
        .get(hint..)
        .and_then(|s| s.find(&quoted).map(|p| hint + p + 1))
        .or_else(|| source.find(&quoted).map(|p| p + 1))
        .unwrap_or(0);
    let line = source.as_bytes()[..start]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32;
    line_span(start, (start + needle.len()).min(source.len()), line)
}

// ---------------------------------------------------------------------------
// 1. Avro JSON Schema (.avsc) & Protocol (.avpr)
// ---------------------------------------------------------------------------

fn parse_avsc_avpr_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(24));
    let mut doc_children = Vec::new();
    let (body, _) = ce_parser_sdk::strip_utf8_bom(source);

    if let Ok(val) = serde_json::from_str::<Value>(body) {
        if let Some(proto_name) = val.get("protocol").and_then(Value::as_str) {
            let ns = val.get("namespace").and_then(Value::as_str).unwrap_or("");
            let mut inner = Vec::new();
            if let Some(types) = val.get("types").and_then(Value::as_array) {
                for t in types {
                    lower_json_schema(&mut arena, source, t, ns, &mut inner, 0);
                }
            }
            let proto_span = find_json_key_span(source, proto_name, 0);
            let mut msg_nodes = Vec::new();
            if let Some(messages) = val.get("messages").and_then(Value::as_object) {
                for (msg_name, msg_def) in messages {
                    let mspan = find_json_key_span(source, msg_name, proto_span.start_byte as usize);
                    let mut ret_type: Option<NodeId> = None;
                    if let Some(resp) = msg_def.get("response") {
                        let mut nested = Vec::new();
                        ret_type = lower_type_ref(&mut arena, source, resp, ns, &mut nested, 0);
                        inner.extend(nested);
                    }
                    let ann = make_tag_ann(&mut arena, mspan, "avro:message", &[proto_name]);
                    let annotations = arena.push_children(&[ann]);
                    let mname = arena.intern_str(msg_name);
                    let fid = arena.alloc(
                        mspan,
                        NodePayload::FunctionDeclaration {
                            kind: FunctionSyntaxKind::Method,
                            name: mname,
                            receiver_type: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations,
                            parameters: NodeRange::EMPTY,
                            return_type: ret_type,
                            body: None,
                        },
                    );
                    arena.set_parents(annotations, fid);
                    msg_nodes.push(fid);
                }
            }
            let pann = make_tag_ann(&mut arena, proto_span, "avro:protocol", &[ns]);
            let annotations = arena.push_children(&[pann]);
            let members = arena.push_children(&msg_nodes);
            let pname = arena.intern_str(proto_name);
            let tid = arena.alloc(
                proto_span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Interface,
                    name: pname,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members,
                },
            );
            arena.set_parents(annotations, tid);
            arena.set_parents(members, tid);
            inner.push(tid);
            wrap_namespace(&mut arena, source, ns, inner, &mut doc_children);
        } else {
            let mut top_nodes = Vec::new();
            let top_ns = val.get("namespace").and_then(Value::as_str).unwrap_or("");
            lower_json_schema(&mut arena, source, &val, top_ns, &mut top_nodes, 0);
            wrap_namespace(&mut arena, source, top_ns, top_nodes, &mut doc_children);
        }
    }

    let range = arena.push_children(&doc_children);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children: range });
    arena.set_parents(range, root);
    arena.root = Some(root);
    (arena, root)
}

fn wrap_namespace(
    arena: &mut UastArena,
    source: &str,
    ns: &str,
    nodes: Vec<NodeId>,
    out: &mut Vec<NodeId>,
) {
    if ns.is_empty() {
        out.extend(nodes);
        return;
    }
    let span = find_json_key_span(source, ns, 0);
    let ns_slice = arena.intern_str(ns);
    let children = arena.push_children(&nodes);
    let nid = arena.alloc(
        span,
        NodePayload::NamespaceDeclaration {
            name: ns_slice,
            modifiers: SyntaxModifiers::NONE,
            is_file_scoped: true,
            children,
        },
    );
    arena.set_parents(children, nid);
    out.push(nid);
}

fn lower_json_schema(
    arena: &mut UastArena,
    source: &str,
    val: &Value,
    inherited_ns: &str,
    out: &mut Vec<NodeId>,
    depth: u8,
) {
    if depth > 16 {
        return;
    }
    match val {
        Value::Array(items) => {
            for item in items {
                lower_json_schema(arena, source, item, inherited_ns, out, depth + 1);
            }
        }
        Value::Object(map) => {
            let kind_str = map.get("type").and_then(Value::as_str).unwrap_or("");
            let own_ns = map
                .get("namespace")
                .and_then(Value::as_str)
                .unwrap_or(inherited_ns);
            match kind_str {
                "record" | "error" => {
                    let Some(name) = map.get("name").and_then(Value::as_str) else {
                        return;
                    };
                    let span = find_json_key_span(source, name, 0);
                    let mut member_ids = Vec::new();
                    if let Some(fields) = map.get("fields").and_then(Value::as_array) {
                        for f in fields {
                            let Some(fname) = f.get("name").and_then(Value::as_str) else {
                                continue;
                            };
                            let fspan = find_json_key_span(source, fname, span.start_byte as usize);
                            let ftype = f.get("type").and_then(|ft| {
                                lower_type_ref(arena, source, ft, own_ns, out, depth + 1)
                            });
                            let fn_slice = arena.intern_str(fname);
                            member_ids.push(arena.alloc(
                                fspan,
                                NodePayload::MemberDeclaration {
                                    kind: MemberSyntaxKind::Field,
                                    name: fn_slice,
                                    modifiers: SyntaxModifiers::PUBLIC,
                                    type_ref: ftype,
                                    initializer: None,
                                    annotations: NodeRange::EMPTY,
                                },
                            ));
                        }
                    }
                    let tag = if kind_str == "error" {
                        "avro:error"
                    } else {
                        "avro:record"
                    };
                    let ann = make_tag_ann(arena, span, tag, &[own_ns]);
                    let annotations = arena.push_children(&[ann]);
                    let members = arena.push_children(&member_ids);
                    let name_slice = arena.intern_str(name);
                    let tid = arena.alloc(
                        span,
                        NodePayload::TypeDeclaration {
                            kind: TypeSyntaxKind::Struct,
                            name: name_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations,
                            base_types: NodeRange::EMPTY,
                            members,
                        },
                    );
                    arena.set_parents(annotations, tid);
                    arena.set_parents(members, tid);
                    out.push(tid);
                }
                "enum" => {
                    let Some(name) = map.get("name").and_then(Value::as_str) else {
                        return;
                    };
                    let span = find_json_key_span(source, name, 0);
                    let mut member_ids = Vec::new();
                    if let Some(syms) = map.get("symbols").and_then(Value::as_array) {
                        for s in syms {
                            if let Some(sym) = s.as_str() {
                                let sspan = find_json_key_span(source, sym, span.start_byte as usize);
                                let sn = arena.intern_str(sym);
                                member_ids.push(arena.alloc(
                                    sspan,
                                    NodePayload::MemberDeclaration {
                                        kind: MemberSyntaxKind::EnumMember,
                                        name: sn,
                                        modifiers: SyntaxModifiers::PUBLIC,
                                        type_ref: None,
                                        initializer: None,
                                        annotations: NodeRange::EMPTY,
                                    },
                                ));
                            }
                        }
                    }
                    let ann = make_tag_ann(arena, span, "avro:enum", &[own_ns]);
                    let annotations = arena.push_children(&[ann]);
                    let members = arena.push_children(&member_ids);
                    let name_slice = arena.intern_str(name);
                    let tid = arena.alloc(
                        span,
                        NodePayload::TypeDeclaration {
                            kind: TypeSyntaxKind::Enum,
                            name: name_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations,
                            base_types: NodeRange::EMPTY,
                            members,
                        },
                    );
                    arena.set_parents(annotations, tid);
                    arena.set_parents(members, tid);
                    out.push(tid);
                }
                "fixed" => {
                    let Some(name) = map.get("name").and_then(Value::as_str) else {
                        return;
                    };
                    let span = find_json_key_span(source, name, 0);
                    let ann = make_tag_ann(arena, span, "avro:fixed", &[own_ns]);
                    let annotations = arena.push_children(&[ann]);
                    let name_slice = arena.intern_str(name);
                    let tid = arena.alloc(
                        span,
                        NodePayload::TypeDeclaration {
                            kind: TypeSyntaxKind::Struct,
                            name: name_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations,
                            base_types: NodeRange::EMPTY,
                            members: NodeRange::EMPTY,
                        },
                    );
                    arena.set_parents(annotations, tid);
                    out.push(tid);
                }
                "array" => {
                    if let Some(items) = map.get("items") {
                        lower_json_schema(arena, source, items, own_ns, out, depth + 1);
                    }
                }
                "map" => {
                    if let Some(values) = map.get("values") {
                        lower_json_schema(arena, source, values, own_ns, out, depth + 1);
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

fn lower_type_ref(
    arena: &mut UastArena,
    source: &str,
    ft: &Value,
    inherited_ns: &str,
    nested_types: &mut Vec<NodeId>,
    depth: u8,
) -> Option<NodeId> {
    if depth > 16 {
        return None;
    }
    match ft {
        Value::String(s) => {
            let short = s.rsplit('.').next().unwrap_or(s);
            if is_avro_primitive(short) {
                return None;
            }
            let span = find_json_key_span(source, s, 0);
            let name = arena.intern_str(short);
            Some(arena.alloc(
                span,
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name,
                    type_args: NodeRange::EMPTY,
                },
            ))
        }
        Value::Array(branches) => {
            let mut chosen: Option<NodeId> = None;
            for b in branches {
                if b.as_str() == Some("null") {
                    continue;
                }
                let tr = lower_type_ref(arena, source, b, inherited_ns, nested_types, depth + 1);
                if chosen.is_none() {
                    chosen = tr;
                }
            }
            chosen
        }
        Value::Object(map) => {
            let kind_str = map.get("type").and_then(Value::as_str).unwrap_or("");
            match kind_str {
                "record" | "error" | "enum" | "fixed" => {
                    lower_json_schema(arena, source, ft, inherited_ns, nested_types, depth + 1);
                    let name = map.get("name").and_then(Value::as_str)?;
                    let span = find_json_key_span(source, name, 0);
                    let ns = arena.intern_str(name);
                    Some(arena.alloc(
                        span,
                        NodePayload::TypeReference {
                            kind: TypeRefKind::Named,
                            name: ns,
                            type_args: NodeRange::EMPTY,
                        },
                    ))
                }
                "array" => map
                    .get("items")
                    .and_then(|i| lower_type_ref(arena, source, i, inherited_ns, nested_types, depth + 1)),
                "map" => map
                    .get("values")
                    .and_then(|v| lower_type_ref(arena, source, v, inherited_ns, nested_types, depth + 1)),
                _ => None,
            }
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 2. Avro IDL (.avdl)
// ---------------------------------------------------------------------------

fn parse_avdl_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 24).max(24));
    let mut doc_children = Vec::new();
    let (body, _) = ce_parser_sdk::strip_utf8_bom(source);

    let mut namespace = String::new();
    let mut current_protocol: Option<(String, TextSpan, Vec<NodeId>)> = None;
    let mut current_type: Option<(String, TypeSyntaxKind, &'static str, TextSpan, Vec<NodeId>)> =
        None;
    let mut brace_depth: i32 = 0;
    let mut proto_depth: i32 = -1;
    let mut type_depth: i32 = -1;
    let mut in_block_comment = false;

    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let line_u32 = line_idx as u32;
        let line = strip_idl_comments(raw_line, &mut in_block_comment);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line_off = subslice_offset(source, raw_line.trim());
        let span = line_span(line_off, (line_off + trimmed.len()).min(source.len()), line_u32);

        // `@namespace("com.acme.events")`
        if let Some(rest) = trimmed.strip_prefix("@namespace(")
            && let Some(end) = rest.find(')')
        {
            let ns_val = rest[..end].trim().trim_matches(['"', '\'']);
            if !ns_val.is_empty() {
                namespace = ns_val.to_owned();
            }
        }

        // `import idl "common.avdl";` / `import schema "order.avsc";` / `import protocol "svc.avpr";`
        if let Some(rest) = trimmed.strip_prefix("import ")
            && let Some(q1) = rest.find('"')
            && let Some(q2) = rest[q1 + 1..].find('"')
        {
            let imp_path = &rest[q1 + 1..q1 + 1 + q2];
            if !imp_path.is_empty() {
                let imp_slice = arena.intern_str(imp_path);
                doc_children.push(arena.alloc(
                    span,
                    NodePayload::ImportDeclaration {
                        source: imp_slice,
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
            }
        }

        let open_braces = trimmed.bytes().filter(|&b| b == b'{').count() as i32;
        let close_braces = trimmed.bytes().filter(|&b| b == b'}').count() as i32;

        // `protocol OrderService {`
        if let Some(pname) = extract_decl_name(trimmed, "protocol ") {
            current_protocol = Some((pname.to_owned(), span, Vec::new()));
            proto_depth = brace_depth + open_braces;
        } else if let Some(rname) = extract_decl_name(trimmed, "record ") {
            current_type = Some((
                rname.to_owned(),
                TypeSyntaxKind::Struct,
                "avro:record",
                span,
                Vec::new(),
            ));
            type_depth = brace_depth + open_braces;
        } else if let Some(ename) = extract_decl_name(trimmed, "error ") {
            current_type = Some((
                ename.to_owned(),
                TypeSyntaxKind::Struct,
                "avro:error",
                span,
                Vec::new(),
            ));
            type_depth = brace_depth + open_braces;
        } else if let Some(ename) = extract_decl_name(trimmed, "enum ") {
            current_type = Some((
                ename.to_owned(),
                TypeSyntaxKind::Enum,
                "avro:enum",
                span,
                Vec::new(),
            ));
            type_depth = brace_depth + open_braces;
        } else if let Some(fname) = extract_decl_name(trimmed, "fixed ") {
            let ann = make_tag_ann(&mut arena, span, "avro:fixed", &[&namespace]);
            let annotations = arena.push_children(&[ann]);
            let n = arena.intern_str(fname);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: n,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members: NodeRange::EMPTY,
                },
            );
            arena.set_parents(annotations, tid);
            doc_children.push(tid);
        } else if let Some((_, tkind, _, _, ref mut members)) = current_type {
            if brace_depth >= type_depth && !trimmed.starts_with('}') && !trimmed.starts_with('@') {
                if tkind == TypeSyntaxKind::Enum {
                    for sym in trimmed.trim_end_matches(';').split(',') {
                        let s = sym.trim();
                        if !s.is_empty() && is_ident(s) {
                            let sn = arena.intern_str(s);
                            members.push(arena.alloc(
                                span,
                                NodePayload::MemberDeclaration {
                                    kind: MemberSyntaxKind::EnumMember,
                                    name: sn,
                                    modifiers: SyntaxModifiers::PUBLIC,
                                    type_ref: None,
                                    initializer: None,
                                    annotations: NodeRange::EMPTY,
                                },
                            ));
                        }
                    }
                } else if let Some((fty, fname)) = parse_idl_field(trimmed) {
                    let tref = (!is_avro_primitive(fty)).then(|| {
                        let ts = arena.intern_str(fty);
                        arena.alloc(
                            span,
                            NodePayload::TypeReference {
                                kind: TypeRefKind::Named,
                                name: ts,
                                type_args: NodeRange::EMPTY,
                            },
                        )
                    });
                    let fn_s = arena.intern_str(fname);
                    members.push(arena.alloc(
                        span,
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Field,
                            name: fn_s,
                            modifiers: SyntaxModifiers::PUBLIC,
                            type_ref: tref,
                            initializer: None,
                            annotations: NodeRange::EMPTY,
                        },
                    ));
                }
            }
        } else if let Some((ref pname, _, ref mut msgs)) = current_protocol
            && brace_depth >= proto_depth
            && !trimmed.starts_with('}')
            && !trimmed.starts_with('@')
            && let Some((ret_ty, mname)) = parse_idl_message(trimmed)
        {
            let ret_ref = (!is_avro_primitive(ret_ty)).then(|| {
                let ts = arena.intern_str(ret_ty);
                arena.alloc(
                    span,
                    NodePayload::TypeReference {
                        kind: TypeRefKind::Named,
                        name: ts,
                        type_args: NodeRange::EMPTY,
                    },
                )
            });
            let ann = make_tag_ann(&mut arena, span, "avro:message", &[pname]);
            let annotations = arena.push_children(&[ann]);
            let mn = arena.intern_str(mname);
            let fid = arena.alloc(
                span,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Method,
                    name: mn,
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    parameters: NodeRange::EMPTY,
                    return_type: ret_ref,
                    body: None,
                },
            );
            arena.set_parents(annotations, fid);
            msgs.push(fid);
        }

        brace_depth = (brace_depth + open_braces - close_braces).max(0);

        if current_type.is_some()
            && brace_depth < type_depth
            && let Some((tname, tkind, tag, tspan, members_vec)) = current_type.take()
        {
            let ann = make_tag_ann(&mut arena, tspan, tag, &[&namespace]);
            let annotations = arena.push_children(&[ann]);
            let members = arena.push_children(&members_vec);
            let n = arena.intern_str(&tname);
            let tid = arena.alloc(
                tspan,
                NodePayload::TypeDeclaration {
                    kind: tkind,
                    name: n,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members,
                },
            );
            arena.set_parents(annotations, tid);
            arena.set_parents(members, tid);
            doc_children.push(tid);
            type_depth = -1;
        }
        if current_protocol.is_some()
            && brace_depth < proto_depth
            && let Some((pname, pspan, msgs_vec)) = current_protocol.take()
        {
            let ann = make_tag_ann(&mut arena, pspan, "avro:protocol", &[&namespace]);
            let annotations = arena.push_children(&[ann]);
            let members = arena.push_children(&msgs_vec);
            let n = arena.intern_str(&pname);
            let tid = arena.alloc(
                pspan,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Interface,
                    name: n,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members,
                },
            );
            arena.set_parents(annotations, tid);
            arena.set_parents(members, tid);
            doc_children.push(tid);
            proto_depth = -1;
        }
    }

    let mut final_children = Vec::new();
    wrap_namespace(&mut arena, source, &namespace, doc_children, &mut final_children);

    let range = arena.push_children(&final_children);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children: range });
    arena.set_parents(range, root);
    arena.root = Some(root);
    (arena, root)
}

fn strip_idl_comments(raw: &str, in_block: &mut bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if *in_block {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block = false;
                i += 2;
            } else {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            *in_block = true;
            i += 2;
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            break;
        } else {
            let ch = raw[i..].chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn extract_decl_name<'a>(line: &'a str, kw: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(kw)?;
    let name = rest
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()?
        .trim();
    (!name.is_empty()).then_some(name)
}

fn is_ident(s: &str) -> bool {
    let mut ch = s.chars();
    ch.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && ch.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn parse_idl_field(line: &str) -> Option<(&str, &str)> {
    let stmt = line.split('=').next()?.trim().trim_end_matches(';').trim();
    if stmt.contains('(') {
        return None;
    }
    let mut parts = stmt.split_whitespace().collect::<Vec<_>>();
    if parts.len() < 2 {
        return None;
    }
    let fname = parts.pop()?.trim_matches('`');
    if !is_ident(fname) {
        return None;
    }
    let raw_ty = parts.pop()?;
    let inner = raw_ty
        .split(['<', '>', '{', '}', ',', '?'])
        .map(str::trim)
        .find(|tok| !tok.is_empty() && !matches!(*tok, "union" | "array" | "map" | "null"))?;
    let short_ty = inner.rsplit('.').next().unwrap_or(inner);
    Some((short_ty, fname))
}

fn parse_idl_message(line: &str) -> Option<(&str, &str)> {
    let paren = line.find('(')?;
    let before = line[..paren].trim();
    let mut parts = before.split_whitespace().collect::<Vec<_>>();
    if parts.len() < 2 {
        return None;
    }
    let mname = parts.pop()?;
    if !is_ident(mname) {
        return None;
    }
    let ret_ty = parts.pop()?.trim_end_matches('?');
    let short = ret_ty.rsplit('.').next().unwrap_or(ret_ty);
    Some((short, mname))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_avsc_record_with_nested_enum_and_type_refs() {
        let src = r#"{
          "type": "record",
          "name": "OrderCreated",
          "namespace": "com.acme.orders",
          "fields": [
            {"name": "orderId", "type": "string"},
            {"name": "customer", "type": ["null", "com.acme.Customer"]},
            {"name": "status", "type": {"type": "enum", "name": "OrderStatus", "symbols": ["NEW", "PAID"]}}
          ]
        }"#;
        let ctx = ParseContext::new("schemas/order_created.avsc", src);
        let (arena, root) = AvroParser.parse_to_uast(&ctx).expect("parse avsc");
        let mut types = Vec::new();
        let mut refs = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::TypeDeclaration { name, .. } => {
                        types.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::TypeReference { name, .. } => {
                        refs.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });
        assert!(types.contains(&"OrderCreated".to_owned()), "got {types:?}");
        assert!(types.contains(&"OrderStatus".to_owned()), "got {types:?}");
        assert!(refs.contains(&"Customer".to_owned()), "got {refs:?}");
    }

    #[test]
    fn parses_avdl_protocol_imports_records_and_messages() {
        let src = r#"
@namespace("com.acme.billing")
protocol BillingProtocol {
  import idl "common.avdl";
  record Invoice {
    string id;
    Customer customer;
  }
  Invoice createInvoice(string orderId);
}
"#;
        let ctx = ParseContext::new("schemas/billing.avdl", src);
        let (arena, root) = AvroParser.parse_to_uast(&ctx).expect("parse avdl");
        let mut imports = Vec::new();
        let mut types = Vec::new();
        let mut funcs = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::ImportDeclaration { source, .. } => {
                        imports.push(arena.slice_trimmed(*source, src).to_owned());
                    }
                    NodePayload::TypeDeclaration { name, .. } => {
                        types.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::FunctionDeclaration { name, .. } => {
                        funcs.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(imports, vec!["common.avdl"]);
        assert!(types.contains(&"Invoice".to_owned()), "got {types:?}");
        assert!(types.contains(&"BillingProtocol".to_owned()), "got {types:?}");
        assert_eq!(funcs, vec!["createInvoice"]);
    }
}
