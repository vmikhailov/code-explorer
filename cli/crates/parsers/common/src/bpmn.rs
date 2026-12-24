//! Pure UAST BPMN 2.0 XML workflow parser (`.bpmn`) — zero `std::fs`.
//!
//! Lowers:
//! - `<bpmn:definitions targetNamespace="...">` -> `NamespaceDeclaration`
//! - `<bpmn:import location="..." namespace="..."/>` -> `ImportDeclaration`
//! - `<bpmn:process id="..." name="...">` -> `TypeDeclaration` (`Annotation("bpmn:process", ...)`)
//! - `<bpmn:serviceTask>`, `<userTask>`, `<scriptTask>`, `<sendTask>`, `<receiveTask>`,
//!   `<businessRuleTask>`, `<manualTask>`, `<task>`, `<callActivity>`, `<subProcess>` ->
//!   `FunctionDeclaration` (`Annotation("bpmn:task", ...)`) + handler `CallExpression`
//! - `<bpmn:startEvent>`, `<endEvent>`, `<intermediateCatchEvent>`, `<intermediateThrowEvent>`,
//!   `<boundaryEvent>` (+ nested `<messageEventDefinition>` / `<timerEventDefinition>` / `<signalEventDefinition>`) ->
//!   `FunctionDeclaration` (`Annotation("bpmn:event", ...)` / `Annotation("bpmn:event_definition", ...)`)
//! - `<bpmn:sequenceFlow sourceRef="..." targetRef="..."/>` -> `CallExpression` (`sequenceFlow`)
//! - `<bpmn:message>`, `<bpmn:signal>` -> `MemberDeclaration` (`Event`)

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    is_test_file_path, line_span, subslice_offset,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind,
    NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan, TypeSyntaxKind,
    UastArena,
};

pub const ID: ParserId = ParserId("bpmn");

#[derive(Debug, Default, Clone, Copy)]
pub struct BpmnParser;

impl FileParser for BpmnParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["bpmn"]
    }

    #[inline]
    fn extraction_policy(&self, _ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_bpmn_to_uast(ctx.source))
    }
}

#[derive(Debug)]
struct OpenProcess {
    name: String,
    span: TextSpan,
    annotations: Vec<NodeId>,
    members: Vec<NodeId>,
}

#[derive(Debug)]
struct OpenElement {
    tag_local: String,
    name: String,
    is_event: bool,
    span: TextSpan,
    annotations: Vec<NodeId>,
    calls: Vec<NodeId>,
}

pub(crate) fn parse_bpmn_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(32));
    let line_starts = build_line_starts(source);
    let mut top_kids = Vec::new();
    let mut proc_stack: Vec<OpenProcess> = Vec::new();
    let mut elem_stack: Vec<OpenElement> = Vec::new();

    let len = source.len();
    let mut i = 0usize;

    while i < len {
        let Some(rel_lt) = source[i..].find('<') else {
            break;
        };
        i += rel_lt;

        if source[i..].starts_with("<!--") {
            if let Some(end_rel) = source[i + 4..].find("-->") {
                i = i + 4 + end_rel + 3;
            } else {
                break;
            }
            continue;
        }
        if source[i..].starts_with("<![CDATA[") {
            if let Some(end_rel) = source[i + 9..].find("]]>") {
                i = i + 9 + end_rel + 3;
            } else {
                break;
            }
            continue;
        }
        if source[i..].starts_with("<?") || source[i..].starts_with("<!") {
            if let Some(end_rel) = source[i + 2..].find('>') {
                i = i + 2 + end_rel + 1;
            } else {
                break;
            }
            continue;
        }

        let Some(tag_end) = find_tag_close(source, i) else {
            break;
        };
        let raw_tag = &source[i..=tag_end];
        let line_0based = line_for_offset(&line_starts, i);
        let sp = line_span(i, tag_end + 1, line_0based);

        if raw_tag.starts_with("</") {
            let close_name = raw_tag[2..raw_tag.len() - 1].trim();
            let local = xml_local_name(close_name);
            if elem_stack
                .last()
                .is_some_and(|e| e.tag_local == local)
                && let Some(el) = elem_stack.pop()
            {
                let fn_id = flush_element(&mut arena, el);
                push_to_process_or_top(&mut proc_stack, &mut top_kids, fn_id);
            } else if matches!(local, "process" | "subProcess")
                && let Some(p) = proc_stack.pop()
            {
                let proc_id = flush_process(&mut arena, p);
                push_to_process_or_top(&mut proc_stack, &mut top_kids, proc_id);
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
            "definitions" => {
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
            "import" => {
                if let Some(loc) = extract_xml_attr(attrs_str, "location")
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
            "process" | "subProcess" => {
                let id_val = extract_xml_attr(attrs_str, "id").unwrap_or("");
                let name_val = extract_xml_attr(attrs_str, "name").unwrap_or(id_val);
                let exec = extract_xml_attr(attrs_str, "isExecutable").unwrap_or("");
                if !name_val.is_empty() {
                    let ann = make_ann(
                        &mut arena,
                        sp,
                        "bpmn:process",
                        &[local, id_val, name_val, exec],
                    );
                    let proc_box = OpenProcess {
                        name: name_val.to_owned(),
                        span: sp,
                        annotations: vec![ann],
                        members: Vec::new(),
                    };
                    if self_closing {
                        let nid = flush_process(&mut arena, proc_box);
                        push_to_process_or_top(&mut proc_stack, &mut top_kids, nid);
                    } else {
                        proc_stack.push(proc_box);
                    }
                }
            }
            "serviceTask"
            | "userTask"
            | "scriptTask"
            | "sendTask"
            | "receiveTask"
            | "businessRuleTask"
            | "manualTask"
            | "task"
            | "callActivity" => {
                let id_val = extract_xml_attr(attrs_str, "id").unwrap_or("");
                let name_val = extract_xml_attr(attrs_str, "name").unwrap_or(id_val);
                if !name_val.is_empty() {
                    let mut anns = vec![make_ann(
                        &mut arena,
                        sp,
                        "bpmn:task",
                        &[local, id_val, name_val],
                    )];
                    let mut calls = Vec::new();
                    for handler_attr in [
                        "implementation",
                        "class",
                        "delegateExpression",
                        "topic",
                        "calledElement",
                        "type",
                    ] {
                        if let Some(hval) = extract_xml_attr(attrs_str, handler_attr)
                            && !hval.is_empty()
                        {
                            anns.push(make_ann(
                                &mut arena,
                                sp,
                                "bpmn:handler",
                                &[handler_attr, hval],
                            ));
                            calls.push(make_call(&mut arena, sp, "", hval, &[]));
                        }
                    }
                    let elem = OpenElement {
                        tag_local: local.to_owned(),
                        name: name_val.to_owned(),
                        is_event: false,
                        span: sp,
                        annotations: anns,
                        calls,
                    };
                    if self_closing {
                        let fn_id = flush_element(&mut arena, elem);
                        push_to_process_or_top(&mut proc_stack, &mut top_kids, fn_id);
                    } else {
                        elem_stack.push(elem);
                    }
                }
            }
            "startEvent"
            | "endEvent"
            | "intermediateCatchEvent"
            | "intermediateThrowEvent"
            | "boundaryEvent" => {
                let id_val = extract_xml_attr(attrs_str, "id").unwrap_or("");
                let name_val = extract_xml_attr(attrs_str, "name").unwrap_or(id_val);
                if !name_val.is_empty() {
                    let anns = vec![make_ann(
                        &mut arena,
                        sp,
                        "bpmn:event",
                        &[local, id_val, name_val],
                    )];
                    let elem = OpenElement {
                        tag_local: local.to_owned(),
                        name: name_val.to_owned(),
                        is_event: true,
                        span: sp,
                        annotations: anns,
                        calls: Vec::new(),
                    };
                    if self_closing {
                        let fn_id = flush_element(&mut arena, elem);
                        push_to_process_or_top(&mut proc_stack, &mut top_kids, fn_id);
                    } else {
                        elem_stack.push(elem);
                    }
                }
            }
            "messageEventDefinition"
            | "timerEventDefinition"
            | "signalEventDefinition"
            | "errorEventDefinition"
            | "conditionalEventDefinition"
            | "escalationEventDefinition" => {
                if let Some(el) = elem_stack.last_mut() {
                    let ref_val = extract_xml_attr(attrs_str, "messageRef")
                        .or_else(|| extract_xml_attr(attrs_str, "signalRef"))
                        .or_else(|| extract_xml_attr(attrs_str, "errorRef"))
                        .unwrap_or("");
                    el.annotations.push(make_ann(
                        &mut arena,
                        sp,
                        "bpmn:event_definition",
                        &[local, ref_val],
                    ));
                }
            }
            "taskDefinition" => {
                if let Some(el) = elem_stack.last_mut()
                    && let Some(t) = extract_xml_attr(attrs_str, "type")
                    && !t.is_empty()
                {
                    el.annotations
                        .push(make_ann(&mut arena, sp, "bpmn:handler", &["type", t]));
                    el.calls.push(make_call(&mut arena, sp, "", t, &[]));
                }
            }
            "sequenceFlow" => {
                let src_ref = extract_xml_attr(attrs_str, "sourceRef").unwrap_or("");
                let dst_ref = extract_xml_attr(attrs_str, "targetRef").unwrap_or("");
                if !src_ref.is_empty() && !dst_ref.is_empty() {
                    let call = make_call(
                        &mut arena,
                        sp,
                        "bpmn",
                        "sequenceFlow",
                        &[src_ref, dst_ref],
                    );
                    push_to_process_or_top(&mut proc_stack, &mut top_kids, call);
                }
            }
            "message" | "signal" | "error" => {
                let id_val = extract_xml_attr(attrs_str, "id").unwrap_or("");
                let name_val = extract_xml_attr(attrs_str, "name").unwrap_or(id_val);
                if !name_val.is_empty() {
                    let ns = arena.intern_str(name_val);
                    let ann = make_ann(&mut arena, sp, "bpmn:signal", &[local, id_val, name_val]);
                    let anns = arena.push_children(&[ann]);
                    let mem = arena.alloc(
                        sp,
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Event,
                            name: ns,
                            modifiers: SyntaxModifiers::PUBLIC,
                            type_ref: None,
                            initializer: None,
                            annotations: anns,
                        },
                    );
                    arena.set_parents(anns, mem);
                    push_to_process_or_top(&mut proc_stack, &mut top_kids, mem);
                }
            }
            _ => {}
        }

        i = tag_end + 1;
    }

    while let Some(el) = elem_stack.pop() {
        let fn_id = flush_element(&mut arena, el);
        push_to_process_or_top(&mut proc_stack, &mut top_kids, fn_id);
    }
    while let Some(p) = proc_stack.pop() {
        let proc_id = flush_process(&mut arena, p);
        push_to_process_or_top(&mut proc_stack, &mut top_kids, proc_id);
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

fn push_to_process_or_top(
    proc_stack: &mut [OpenProcess],
    top_kids: &mut Vec<NodeId>,
    node: NodeId,
) {
    if let Some(p) = proc_stack.last_mut() {
        p.members.push(node);
    } else {
        top_kids.push(node);
    }
}

fn flush_process(arena: &mut UastArena, proc_box: OpenProcess) -> NodeId {
    let ns = arena.intern_str(&proc_box.name);
    let anns = arena.push_children(&proc_box.annotations);
    let mems = arena.push_children(&proc_box.members);
    let ty = arena.alloc(
        proc_box.span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name: ns,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: anns,
            base_types: NodeRange::EMPTY,
            members: mems,
        },
    );
    arena.set_parents(anns, ty);
    arena.set_parents(mems, ty);
    ty
}

fn flush_element(arena: &mut UastArena, elem: OpenElement) -> NodeId {
    let ns = arena.intern_str(&elem.name);
    let anns = arena.push_children(&elem.annotations);
    let body = if elem.calls.is_empty() {
        None
    } else {
        let stmts = arena.push_children(&elem.calls);
        let blk = arena.alloc(
            elem.span,
            NodePayload::BlockStatement {
                statements: stmts,
                has_comment: false,
            },
        );
        arena.set_parents(stmts, blk);
        Some(blk)
    };
    let fn_id = arena.alloc(
        elem.span,
        NodePayload::FunctionDeclaration {
            kind: if elem.is_event {
                FunctionSyntaxKind::Function
            } else {
                FunctionSyntaxKind::Method
            },
            name: ns,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: anns,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body,
        },
    );
    arena.set_parents(anns, fn_id);
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    fn_id
}

fn make_ann(arena: &mut UastArena, sp: TextSpan, tag: &str, args: &[&str]) -> NodeId {
    let mut arg_ids = Vec::with_capacity(args.len());
    for &a in args {
        let s = arena.intern_str(a);
        arg_ids.push(arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: s,
            },
        ));
    }
    let range = arena.push_children(&arg_ids);
    let ts = arena.intern_str(tag);
    let ann = arena.alloc(
        sp,
        NodePayload::Annotation {
            name: ts,
            arguments: range,
        },
    );
    arena.set_parents(range, ann);
    ann
}

fn make_call(
    arena: &mut UastArena,
    sp: TextSpan,
    recv: &str,
    meth: &str,
    args: &[&str],
) -> NodeId {
    let mut arg_ids = Vec::with_capacity(args.len());
    for &a in args {
        let vs = arena.intern_str(a);
        let lit = arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: vs,
            },
        );
        let arg = arena.alloc(
            sp,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(lit),
            },
        );
        arena.set_parent(lit, arg);
        arg_ids.push(arg);
    }
    let arg_range = arena.push_children(&arg_ids);
    let rs = if recv.is_empty() {
        SourceSlice::EMPTY
    } else {
        arena.intern_str(recv)
    };
    let ms = arena.intern_str(meth);
    let call = arena.alloc(
        sp,
        NodePayload::CallExpression {
            kind: if recv.is_empty() {
                CallSyntaxKind::Function
            } else {
                CallSyntaxKind::Method
            },
            semantics: CallValueSemantics::None,
            callee: None,
            receiver: rs,
            method: ms,
            arguments: arg_range,
        },
    );
    arena.set_parents(arg_range, call);
    call
}

fn xml_local_name(raw: &str) -> &str {
    raw.rsplit(':').next().unwrap_or(raw)
}

fn find_tag_close(src: &str, lt_pos: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = lt_pos + 1;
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

fn extract_xml_attr<'a>(attrs: &'a str, attr_local: &str) -> Option<&'a str> {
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
        {
            i += 1;
        }
        let raw_attr = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let Some(&q) = bytes.get(i) else {
            break;
        };
        if q != b'"' && q != b'\'' {
            continue;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != q {
            i += 1;
        }
        let val = &attrs[val_start..i];
        if i < bytes.len() {
            i += 1;
        }
        if xml_local_name(raw_attr) == attr_local {
            return Some(val);
        }
    }
    None
}

fn build_line_starts(src: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (i, &b) in src.as_bytes().iter().enumerate() {
        if b == b'\n' {
            starts.push(i + 1);
        }
    }
    starts
}

fn line_for_offset(starts: &[usize], off: usize) -> u32 {
    match starts.binary_search(&off) {
        Ok(i) => i as u32,
        Err(i) => i.saturating_sub(1) as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bpmn_process_tasks_events_and_sequence_flows() {
        let src = r#"<?xml version="1.0" encoding="UTF-8"?>
<bpmn:definitions xmlns:bpmn="http://www.omg.org/spec/BPMN/20100524/MODEL"
                  xmlns:camunda="http://camunda.org/schema/1.0/bpmn"
                  targetNamespace="http://example.com/orders">
  <bpmn:message id="MsgOrder" name="OrderPlaced"/>
  <bpmn:process id="OrderFulfillment" name="OrderFulfillment" isExecutable="true">
    <bpmn:startEvent id="Start_1" name="OrderReceived">
      <bpmn:messageEventDefinition messageRef="MsgOrder"/>
    </bpmn:startEvent>
    <bpmn:serviceTask id="Task_Charge" name="ChargeCard" camunda:delegateExpression="${chargeDelegate}"/>
    <bpmn:userTask id="Task_Review" name="ManualReview"/>
    <bpmn:sequenceFlow id="Flow_1" sourceRef="Start_1" targetRef="Task_Charge"/>
    <bpmn:sequenceFlow id="Flow_2" sourceRef="Task_Charge" targetRef="Task_Review"/>
    <bpmn:endEvent id="End_1" name="Done"/>
  </bpmn:process>
</bpmn:definitions>
"#;
        let (arena, _) = BpmnParser
            .parse_to_uast(&ParseContext::new("workflows/order.bpmn", src))
            .expect("parse bpmn");

        let namespaces: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::NamespaceDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(namespaces, vec!["http://example.com/orders"]);

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(types, vec!["OrderFulfillment"]);

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"OrderReceived"));
        assert!(fns.contains(&"ChargeCard"));
        assert!(fns.contains(&"ManualReview"));
        assert!(fns.contains(&"Done"));

        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(arena.slice_str(*method, src)),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&"sequenceFlow"));
        assert!(calls.contains(&"${chargeDelegate}"));
    }
}
