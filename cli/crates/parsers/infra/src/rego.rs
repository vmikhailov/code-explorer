//! Pure UAST Tree-sitter OPA Rego parser (`*.rego`) powered by `arborium-rego`.

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, first_child_of_kind_id,
    is_generic_test_dir, is_kind, node_text_trimmed, parse_tree, subslice_offset, ts_node_slice,
    ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, UastArena,
};
use tree_sitter::{Language, Node};

use crate::uast_util::make_tag_ann;

pub const ID: ParserId = ParserId("rego");

static REGO_LANGUAGE: LazyLock<Language> = LazyLock::new(|| arborium_rego::language().into());

define_node_kinds! {
    struct RegoKinds {
        module => "module",
        rule => "rule",
        package => "package",
        import => "import",
        policy => "policy",
        ref_node => "ref",
        rule_head => "rule_head",
        rule_args => "rule_args",
        var => "var",
        expr_call => "expr_call",
        fn_name => "fn_name",
    }
}

static REGO_KINDS: LazyLock<RegoKinds> =
    LazyLock::new(|| RegoKinds::from_language(&REGO_LANGUAGE));

/// Pure UAST Open Policy Agent (Rego) policy parser (`*.rego`).
#[derive(Debug, Default, Clone, Copy)]
pub struct RegoParser;

impl FileParser for RegoParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["rego"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with("_test.rego") || is_generic_test_dir(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let tree = parse_tree(&REGO_LANGUAGE, ctx.source, "rego")?;
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));
        let mut children = Vec::new();
        visit_rego(&mut arena, tree.root_node(), ctx.source, &mut children);
        let range = arena.push_children(&children);
        let root = arena.alloc(
            ts_node_span(tree.root_node()),
            NodePayload::Document { children: range },
        );
        arena.set_parents(range, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn visit_rego(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let k = &*REGO_KINDS;
    if is_kind(node, k.module) {
        lower_module(arena, node, src, out);
        return;
    } else if is_kind(node, k.rule) {
        if let Some(id) = lower_rule(arena, node, src) {
            out.push(id);
        }
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        visit_rego(arena, child, src, out);
    }
}

fn lower_module(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let k = &*REGO_KINDS;
    let mut cursor = node.walk();
    let children: Vec<Node<'_>> = node.named_children(&mut cursor).collect();
    let mut i = 0;
    while i < children.len() {
        let child = children[i];
        if is_kind(child, k.package) {
            if let Some(&ref_node) = children.get(i + 1)
                && is_kind(ref_node, k.ref_node)
                && !node_text_trimmed(ref_node, src).is_empty()
            {
                let mut span = ts_node_span(child);
                let rspan = ts_node_span(ref_node);
                span.end_byte = rspan.end_byte;
                span.end_line = rspan.end_line;
                span.end_col = rspan.end_col;
                out.push(arena.alloc(
                    span,
                    NodePayload::NamespaceDeclaration {
                        name: ts_node_slice(ref_node),
                        modifiers: SyntaxModifiers::NONE,
                        is_file_scoped: true,
                        children: NodeRange::EMPTY,
                    },
                ));
                i += 2;
                continue;
            }
        } else if is_kind(child, k.import) {
            if let Some(&ref_node) = children.get(i + 1)
                && is_kind(ref_node, k.ref_node)
            {
                let target = node_text_trimmed(ref_node, src);
                if !target.is_empty()
                    && target != "rego.v1"
                    && !target.starts_with("future.keywords")
                {
                    out.push(arena.alloc(
                        ts_node_span(ref_node),
                        NodePayload::ImportDeclaration {
                            source: ts_node_slice(ref_node),
                            alias: SourceSlice::EMPTY,
                            modifiers: SyntaxModifiers::NONE,
                            is_reexport: false,
                            is_wildcard: false,
                            specifiers: NodeRange::EMPTY,
                        },
                    ));
                }
                i += 2;
                continue;
            }
        } else if is_kind(child, k.policy) || is_kind(child, k.rule) {
            visit_rego(arena, child, src, out);
        }
        i += 1;
    }
}

fn lower_rule(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*REGO_KINDS;
    let head = first_child_of_kind_id(node, k.rule_head)?;
    let rule_name = extract_rule_name(head, src)?;
    let span = ts_node_span(node);

    let has_args = first_child_of_kind_id(head, k.rule_args).is_some();
    let is_default = node_text_trimmed(node, src).starts_with("default ");
    let is_test_rule = rule_name.starts_with("test_");

    let kind_label = if is_test_rule {
        "rego_test"
    } else if has_args {
        "rego_function"
    } else {
        "rego_rule"
    };

    let mut anns = vec![make_tag_ann(
        arena,
        span,
        "rego:rule",
        &[kind_label, if is_default { "true" } else { "false" }],
    )];

    let mut calls = Vec::new();
    collect_rule_body_refs(arena, node, src, &mut calls, &mut anns);

    let body = if calls.is_empty() {
        None
    } else {
        let stmts = arena.push_children(&calls);
        let blk = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: stmts,
                has_comment: false,
            },
        );
        arena.set_parents(stmts, blk);
        Some(blk)
    };

    let off = subslice_offset(src, rule_name);
    let annotations = arena.push_children(&anns);
    let fid = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name: SourceSlice::new(off, off + rule_name.len()),
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body,
        },
    );
    arena.set_parents(annotations, fid);
    if let Some(b) = body {
        arena.set_parent(b, fid);
    }
    Some(fid)
}

fn extract_rule_name<'a>(head: Node<'_>, src: &'a str) -> Option<&'a str> {
    let k = &*REGO_KINDS;
    if let Some(var) = first_child_of_kind_id(head, k.var) {
        let t = node_text_trimmed(var, src);
        return (!t.is_empty()).then_some(t);
    }
    if let Some(r) = first_child_of_kind_id(head, k.ref_node) {
        let text = node_text_trimmed(r, src);
        let head_part = text.split(['.', '[']).next().unwrap_or("");
        return (!head_part.is_empty()).then_some(head_part);
    }
    None
}

fn collect_rule_body_refs(
    arena: &mut UastArena,
    node: Node<'_>,
    src: &str,
    calls: &mut Vec<NodeId>,
    anns: &mut Vec<NodeId>,
) {
    let k = &*REGO_KINDS;
    if is_kind(node, k.expr_call) {
        if let Some(fn_name) = first_child_of_kind_id(node, k.fn_name) {
            let name = node_text_trimmed(fn_name, src);
            if !name.is_empty() && !is_rego_builtin(name) {
                calls.push(arena.alloc(
                    ts_node_span(node),
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Function,
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: SourceSlice::EMPTY,
                        method: ts_node_slice(fn_name),
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
        }
    } else if is_kind(node, k.ref_node) {
        let text = node_text_trimmed(node, src);
        if text.starts_with("data.") {
            let clean = text.split(['[', '(']).next().unwrap_or(text);
            if !clean.is_empty() {
                anns.push(make_tag_ann(
                    arena,
                    ts_node_span(node),
                    "rego:data_ref",
                    &[clean],
                ));
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_rule_body_refs(arena, child, src, calls, anns);
    }
}

fn is_rego_builtin(name: &str) -> bool {
    matches!(
        name,
        "count"
            | "sprintf"
            | "concat"
            | "startswith"
            | "endswith"
            | "contains"
            | "lower"
            | "upper"
            | "trim"
            | "split"
            | "replace"
            | "regex.match"
            | "time.now_ns"
            | "is_string"
            | "is_number"
            | "is_boolean"
            | "is_array"
            | "is_object"
            | "is_set"
            | "to_number"
            | "json.marshal"
            | "json.unmarshal"
            | "base64.decode"
            | "base64.encode"
    )
}
