//! Pure UAST WSDL 1.1/2.0 & XML Schema (XSD) contract parser (`.wsdl`, `.xsd`).
//!
//! Lowers:
//! - `targetNamespace` -> `NamespaceDeclaration`
//! - `<wsdl:import>`, `<xs:import>`, `<xs:include>` -> `ImportDeclaration`
//! - `<wsdl:service>` / `<wsdl:portType>` / `<wsdl:interface>` -> `TypeDeclaration`
//!   with `wsdl:service` / `wsdl:portType` / `wsdl:address` annotations and child
//!   `FunctionDeclaration` (`wsdl:operation`) nodes
//! - `<wsdl:message>`, `<xs:complexType>`, `<xs:simpleType>`, `<xs:element>` ->
//!   `TypeDeclaration` + `MemberDeclaration` (`xsd:type` / `xsd:element`)

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    line_span, subslice_offset,
};
use ce_uast::{
    FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("wsdl");

#[derive(Debug, Default, Clone, Copy)]
pub struct WsdlParser;

impl FileParser for WsdlParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["wsdl", "xsd"]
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
        Ok(parse_wsdl_xsd_to_uast(ctx.source))
    }
}

#[derive(Debug)]
struct OpenContainer {
    kind: ContainerKind,
    name: String,
    span: TextSpan,
    annotations: Vec<NodeId>,
    members: Vec<NodeId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContainerKind {
    Service,
    PortType,
    Message,
    ComplexType,
    SimpleType,
}

fn parse_wsdl_xsd_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(32));
    let mut top_kids = Vec::new();
    let mut stack: Vec<OpenContainer> = Vec::new();

    let line_starts = build_line_starts(source);
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        let Some(rel_lt) = source[i..].find('<') else {
            break;
        };
        i += rel_lt;

        // Skip XML comments `<!-- ... -->`
        if source[i..].starts_with("<!--") {
            if let Some(end_rel) = source[i + 4..].find("-->") {
                i = i + 4 + end_rel + 3;
            } else {
                break;
            }
            continue;
        }
        // Skip CDATA `<![CDATA[ ... ]]>`
        if source[i..].starts_with("<![CDATA[") {
            if let Some(end_rel) = source[i + 9..].find("]]>") {
                i = i + 9 + end_rel + 3;
            } else {
                break;
            }
            continue;
        }
        // Skip processing instructions `<? ... ?>` and declarations `<!DOCTYPE ...>`
        if source[i..].starts_with("<?") || source[i..].starts_with("<!") {
            if let Some(end_rel) = source[i + 2..].find('>') {
                i = i + 2 + end_rel + 1;
            } else {
                break;
            }
            continue;
        }

        // Locate matching `>` respecting quoted attribute values
        let Some(tag_end) = find_tag_close(source, i) else {
            break;
        };
        let raw_tag = &source[i..=tag_end];
        let line_0based = line_for_offset(&line_starts, i);
        let sp = line_span(i, tag_end + 1, line_0based);

        if raw_tag.starts_with("</") {
            let close_name = raw_tag[2..raw_tag.len() - 1].trim();
            let local = xml_local_name(close_name);
            if matches_container_close(stack.last(), local)
                && let Some(c) = stack.pop()
            {
                let node = flush_container(&mut arena, c);
                if let Some(parent) = stack.last_mut() {
                    parent.members.push(node);
                } else {
                    top_kids.push(node);
                }
            }
            i = tag_end + 1;
            continue;
        }

        let self_closing = raw_tag.ends_with("/>");
        let inner = if self_closing {
            &raw_tag[1..raw_tag.len() - 2]
        } else {
            &raw_tag[1..raw_tag.len() - 1]
        };
        let tag_name_end = inner
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(inner.len());
        let raw_name = &inner[..tag_name_end];
        let attrs_str = &inner[tag_name_end..];
        let local = xml_local_name(raw_name);

        match local {
            "definitions" | "description" | "schema" => {
                if let Some(tns) = extract_xml_attr(attrs_str, "targetNamespace") {
                    let off = subslice_offset(source, tns);
                    top_kids.push(arena.alloc(
                        sp,
                        NodePayload::NamespaceDeclaration {
                            name: SourceSlice::new(off, off + tns.len()),
                            modifiers: SyntaxModifiers::NONE,
                            is_file_scoped: true,
                            children: NodeRange::EMPTY,
                        },
                    ));
                }
            }
            "import" | "include" => {
                if let Some(loc) = extract_xml_attr(attrs_str, "schemaLocation")
                    .or_else(|| extract_xml_attr(attrs_str, "location"))
                    .or_else(|| extract_xml_attr(attrs_str, "namespace"))
                {
                    let off = subslice_offset(source, loc);
                    top_kids.push(arena.alloc(
                        sp,
                        NodePayload::ImportDeclaration {
                            source: SourceSlice::new(off, off + loc.len()),
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ));
                }
            }
            "service" => {
                if let Some(name) = extract_xml_attr(attrs_str, "name") {
                    let ann = make_ann(&mut arena, sp, "wsdl:service", &[name]);
                    let container = OpenContainer {
                        kind: ContainerKind::Service,
                        name: name.to_owned(),
                        span: sp,
                        annotations: vec![ann],
                        members: Vec::new(),
                    };
                    if self_closing {
                        top_kids.push(flush_container(&mut arena, container));
                    } else {
                        stack.push(container);
                    }
                }
            }
            "portType" | "interface" => {
                if let Some(name) = extract_xml_attr(attrs_str, "name") {
                    let ann = make_ann(&mut arena, sp, "wsdl:portType", &[name]);
                    let container = OpenContainer {
                        kind: ContainerKind::PortType,
                        name: name.to_owned(),
                        span: sp,
                        annotations: vec![ann],
                        members: Vec::new(),
                    };
                    if self_closing {
                        top_kids.push(flush_container(&mut arena, container));
                    } else {
                        stack.push(container);
                    }
                }
            }
            "operation" => {
                if let Some(parent) = stack.last_mut()
                    && matches!(parent.kind, ContainerKind::PortType | ContainerKind::Service)
                    && let Some(op_name) = extract_xml_attr(attrs_str, "name")
                {
                    let ann = make_ann(&mut arena, sp, "wsdl:operation", &[op_name]);
                    let anns = arena.push_children(&[ann]);
                    let off = subslice_offset(source, op_name);
                    let fn_node = arena.alloc(
                        sp,
                        NodePayload::FunctionDeclaration {
                            kind: FunctionSyntaxKind::Method,
                            name: SourceSlice::new(off, off + op_name.len()),
                            receiver_type: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations: anns,
                            parameters: NodeRange::EMPTY,
                            return_type: None,
                            body: None,
                        },
                    );
                    parent.members.push(fn_node);
                }
            }
            "address" => {
                if let Some(loc) = extract_xml_attr(attrs_str, "location") {
                    let ann = make_ann(&mut arena, sp, "wsdl:address", &[loc]);
                    if let Some(parent) = stack.last_mut()
                        && parent.kind == ContainerKind::Service
                    {
                        parent.annotations.push(ann);
                    } else {
                        top_kids.push(ann);
                    }
                }
            }
            "message" => {
                if let Some(name) = extract_xml_attr(attrs_str, "name") {
                    let ann = make_ann(&mut arena, sp, "wsdl:message", &[name]);
                    let container = OpenContainer {
                        kind: ContainerKind::Message,
                        name: name.to_owned(),
                        span: sp,
                        annotations: vec![ann],
                        members: Vec::new(),
                    };
                    if self_closing {
                        top_kids.push(flush_container(&mut arena, container));
                    } else {
                        stack.push(container);
                    }
                }
            }
            "part" => {
                if let Some(parent) = stack.last_mut()
                    && parent.kind == ContainerKind::Message
                    && let Some(pname) = extract_xml_attr(attrs_str, "name")
                {
                    let tref = extract_xml_attr(attrs_str, "element")
                        .or_else(|| extract_xml_attr(attrs_str, "type"))
                        .map(|t| alloc_type_ref(&mut arena, source, t, line_0based));
                    let off = subslice_offset(source, pname);
                    parent.members.push(arena.alloc(
                        sp,
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Field,
                            name: SourceSlice::new(off, off + pname.len()),
                            modifiers: SyntaxModifiers::PUBLIC,
                            type_ref: tref,
                            annotations: NodeRange::EMPTY,
                            initializer: None,
                        },
                    ));
                }
            }
            "complexType" | "simpleType" => {
                if let Some(name) = extract_xml_attr(attrs_str, "name") {
                    let kind = if local == "complexType" {
                        ContainerKind::ComplexType
                    } else {
                        ContainerKind::SimpleType
                    };
                    let ann = make_ann(&mut arena, sp, "xsd:type", &[name]);
                    let container = OpenContainer {
                        kind,
                        name: name.to_owned(),
                        span: sp,
                        annotations: vec![ann],
                        members: Vec::new(),
                    };
                    if self_closing {
                        let node = flush_container(&mut arena, container);
                        if let Some(parent) = stack.last_mut() {
                            parent.members.push(node);
                        } else {
                            top_kids.push(node);
                        }
                    } else {
                        stack.push(container);
                    }
                }
            }
            "element" | "attribute" => {
                if let Some(ename) = extract_xml_attr(attrs_str, "name") {
                    let tref = extract_xml_attr(attrs_str, "type")
                        .map(|t| alloc_type_ref(&mut arena, source, t, line_0based));
                    let off = subslice_offset(source, ename);
                    if let Some(parent) = stack.last_mut() {
                        parent.members.push(arena.alloc(
                            sp,
                            NodePayload::MemberDeclaration {
                                kind: MemberSyntaxKind::Field,
                                name: SourceSlice::new(off, off + ename.len()),
                                modifiers: SyntaxModifiers::PUBLIC,
                                type_ref: tref,
                                annotations: NodeRange::EMPTY,
                                initializer: None,
                            },
                        ));
                    } else if local == "element" {
                        let ann = make_ann(&mut arena, sp, "xsd:element", &[ename]);
                        let anns = arena.push_children(&[ann]);
                        top_kids.push(arena.alloc(
                            sp,
                            NodePayload::TypeDeclaration {
                                kind: TypeSyntaxKind::Struct,
                                name: SourceSlice::new(off, off + ename.len()),
                                modifiers: SyntaxModifiers::PUBLIC,
                                annotations: anns,
                                base_types: NodeRange::EMPTY,
                                members: NodeRange::EMPTY,
                            },
                        ));
                    }
                }
            }
            _ => {}
        }

        i = tag_end + 1;
    }

    // Flush any unclosed containers on malformed XML
    while let Some(c) = stack.pop() {
        let node = flush_container(&mut arena, c);
        if let Some(parent) = stack.last_mut() {
            parent.members.push(node);
        } else {
            top_kids.push(node);
        }
    }

    let children = arena.push_children(&top_kids);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: line_starts.len().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

fn matches_container_close(top: Option<&OpenContainer>, local: &str) -> bool {
    let Some(c) = top else { return false };
    matches!(
        (c.kind, local),
        (ContainerKind::Service, "service")
            | (ContainerKind::PortType, "portType" | "interface")
            | (ContainerKind::Message, "message")
            | (ContainerKind::ComplexType, "complexType")
            | (ContainerKind::SimpleType, "simpleType")
    )
}

fn flush_container(arena: &mut UastArena, c: OpenContainer) -> NodeId {
    let kind = match c.kind {
        ContainerKind::Service | ContainerKind::PortType => TypeSyntaxKind::Interface,
        ContainerKind::Message | ContainerKind::ComplexType | ContainerKind::SimpleType => {
            TypeSyntaxKind::Struct
        }
    };
    let name_slice = arena.intern_str(&c.name);
    let anns = arena.push_children(&c.annotations);
    let members = arena.push_children(&c.members);
    arena.alloc(
        c.span,
        NodePayload::TypeDeclaration {
            kind,
            name: name_slice,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: anns,
            base_types: NodeRange::EMPTY,
            members,
        },
    )
}

fn alloc_type_ref(arena: &mut UastArena, source: &str, raw_type: &str, line_0based: u32) -> NodeId {
    let local = xml_local_name(raw_type);
    let off = subslice_offset(source, local);
    arena.alloc(
        line_span(off, off + local.len(), line_0based),
        NodePayload::TypeReference {
            kind: TypeRefKind::Named,
            name: SourceSlice::new(off, off + local.len()),
            type_args: NodeRange::EMPTY,
        },
    )
}

fn make_ann(arena: &mut UastArena, sp: TextSpan, tag: &str, args: &[&str]) -> NodeId {
    let name = arena.intern_str(tag);
    let mut arg_ids = Vec::with_capacity(args.len());
    for &a in args {
        let val = arena.intern_str(a);
        arg_ids.push(arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: val,
            },
        ));
    }
    let range = arena.push_children(&arg_ids);
    arena.alloc(
        sp,
        NodePayload::Annotation {
            name,
            arguments: range,
        },
    )
}

fn xml_local_name(raw: &str) -> &str {
    raw.rsplit_once(':').map(|(_, l)| l).unwrap_or(raw)
}

fn find_tag_close(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut i = start + 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn extract_xml_attr<'a>(attrs: &'a str, target: &str) -> Option<&'a str> {
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            i += 1;
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || (bytes[i] != b'"' && bytes[i] != b'\'') {
            continue;
        }
        let q = bytes[i];
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != q {
            i += 1;
        }
        let val = attrs[val_start..i].trim();
        if i < bytes.len() {
            i += 1;
        }
        if name == target && !val.is_empty() {
            return Some(val);
        }
    }
    None
}

fn build_line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in source.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn line_for_offset(line_starts: &[usize], offset: usize) -> u32 {
    match line_starts.binary_search(&offset) {
        Ok(i) => i as u32,
        Err(i) => i.saturating_sub(1) as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wsdl_service_port_type_operations_and_soap_address() {
        let src = r#"<?xml version="1.0" encoding="utf-8"?>
<wsdl:definitions xmlns:wsdl="http://schemas.xmlsoap.org/wsdl/"
                  xmlns:soap="http://schemas.xmlsoap.org/wsdl/soap/"
                  xmlns:xs="http://www.w3.org/2001/XMLSchema"
                  targetNamespace="urn:acme:billing:v1">
  <wsdl:types>
    <xs:schema targetNamespace="urn:acme:billing:v1">
      <xs:import namespace="urn:acme:common" schemaLocation="CommonTypes.xsd" />
      <xs:complexType name="InvoiceRequest">
        <xs:sequence>
          <xs:element name="InvoiceId" type="xs:string" />
        </xs:sequence>
      </xs:complexType>
    </xs:schema>
  </wsdl:types>
  <wsdl:portType name="BillingPortType">
    <wsdl:operation name="GetInvoice">
      <wsdl:input message="tns:GetInvoiceInput" />
    </wsdl:operation>
    <wsdl:operation name="CreateInvoice" />
  </wsdl:portType>
  <wsdl:service name="BillingService">
    <wsdl:port name="BillingPort" binding="tns:BillingSoapBinding">
      <soap:address location="https://billing.example.com/soap/v1" />
    </wsdl:port>
  </wsdl:service>
</wsdl:definitions>
"#;
        let ctx = ParseContext::new("contracts/Billing.wsdl", src);
        let (arena, root) = WsdlParser.parse_to_uast(&ctx).expect("parse wsdl");
        let mut types = Vec::new();
        let mut ops = Vec::new();
        let mut imports = Vec::new();
        let mut addresses = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id) {
                match &node.payload {
                    NodePayload::TypeDeclaration { name, .. } => {
                        types.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::FunctionDeclaration { name, .. } => {
                        ops.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::ImportDeclaration { source, .. } => {
                        imports.push(arena.slice_trimmed(*source, src).to_owned());
                    }
                    NodePayload::Annotation { name, arguments }
                        if arena.slice_trimmed(*name, src) == "wsdl:address" =>
                    {
                        for &aid in arena.children_of(*arguments) {
                            if let Some(an) = arena.get(aid)
                                && let NodePayload::LiteralExpression { value, .. } = &an.payload
                            {
                                addresses.push(arena.slice_trimmed(*value, src).to_owned());
                            }
                        }
                    }
                    _ => {}
                }
            }
            true
        });
        assert!(types.contains(&"InvoiceRequest".to_owned()));
        assert!(types.contains(&"BillingPortType".to_owned()));
        assert!(types.contains(&"BillingService".to_owned()));
        assert_eq!(ops, vec!["GetInvoice", "CreateInvoice"]);
        assert_eq!(imports, vec!["CommonTypes.xsd"]);
        assert_eq!(addresses, vec!["https://billing.example.com/soap/v1"]);
    }
}
