//! Pure UAST Tree-sitter Bazel / Starlark parser (`BUILD`, `BUILD.bazel`, `WORKSPACE`,
//! `WORKSPACE.bazel`, `MODULE.bazel`, `*.bzl`, `*.bazel`, `*.star`).

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, is_kind,
    node_text_trimmed, parse_tree, subslice_offset, ts_node_slice, ts_node_span,
};
use ce_uast::{
    FunctionSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers,
    TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use crate::uast_util::make_tag_ann;

pub const ID: ParserId = ParserId("starlark");

static STARLARK_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_starlark::LANGUAGE.into());

define_node_kinds! {
    struct StarlarkKinds {
        function_definition => "function_definition",
        call => "call",
        keyword_argument => "keyword_argument",
        string => "string",
    }
}

static STARLARK_KINDS: LazyLock<StarlarkKinds> =
    LazyLock::new(|| StarlarkKinds::from_language(&STARLARK_LANGUAGE));

/// Pure UAST Tree-sitter Bazel / Starlark build graph parser.
#[derive(Debug, Default, Clone, Copy)]
pub struct StarlarkParser;

impl FileParser for StarlarkParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["bzl", "bazel", "bzlmod", "star"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &[
            "BUILD",
            "BUILD.bazel",
            "WORKSPACE",
            "WORKSPACE.bazel",
            "MODULE.bazel",
        ]
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let tree = parse_tree(&STARLARK_LANGUAGE, ctx.source, "starlark")?;
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));
        let mut children = Vec::new();
        visit_starlark(&mut arena, tree.root_node(), ctx.source, &mut children);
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

fn visit_starlark(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let k = &*STARLARK_KINDS;
    if is_kind(node, k.function_definition) {
        if let Some(name_node) = node.child_by_field_name("name")
            && !node_text_trimmed(name_node, src).is_empty()
        {
            out.push(arena.alloc(
                ts_node_span(node),
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Function,
                    name: ts_node_slice(name_node),
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body: None,
                },
            ));
        }
        return;
    } else if is_kind(node, k.call) {
        lower_call(arena, node, src, out);
        return;
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        visit_starlark(arena, child, src, out);
    }
}

fn lower_call(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let Some(fn_node) = node.child_by_field_name("function") else {
        return;
    };
    let callee = node_text_trimmed(fn_node, src);
    let Some(args) = node.child_by_field_name("arguments") else {
        return;
    };
    let span = ts_node_span(node);

    if callee == "load" {
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            if let Some(label) = extract_string_literal(arg, src) {
                let off = subslice_offset(src, label);
                out.push(arena.alloc(
                    span,
                    NodePayload::ImportDeclaration {
                        source: SourceSlice::new(off, off + label.len()),
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
                break;
            }
        }
        return;
    }

    if callee == "bazel_dep" {
        let mut dep_name = None;
        let mut version = None;
        let mut cursor = args.walk();
        for arg in args.named_children(&mut cursor) {
            if is_kind(arg, STARLARK_KINDS.keyword_argument) {
                let key = arg
                    .child_by_field_name("name")
                    .map(|n| node_text_trimmed(n, src))
                    .unwrap_or("");
                let val = arg
                    .child_by_field_name("value")
                    .and_then(|v| extract_string_literal(v, src));
                match key {
                    "name" => dep_name = val,
                    "version" => version = val,
                    _ => {}
                }
            }
        }
        if let Some(name) = dep_name {
            let off = subslice_offset(src, name);
            let ann = make_tag_ann(arena, span, "bazel:dep", &[name, version.unwrap_or("")]);
            let annotations = arena.push_children(&[ann]);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::ObjectSingleton,
                    name: SourceSlice::new(off, off + name.len()),
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members: NodeRange::EMPTY,
                },
            );
            arena.set_parents(annotations, tid);
            out.push(tid);
        }
        return;
    }

    // Check for Bazel rule invocation with `name = "..."`
    let mut target_name: Option<&str> = None;
    let mut deps: Vec<&str> = Vec::new();
    let mut srcs: Vec<&str> = Vec::new();

    let mut cursor = args.walk();
    for arg in args.named_children(&mut cursor) {
        if is_kind(arg, STARLARK_KINDS.keyword_argument) {
            let Some(key_node) = arg.child_by_field_name("name") else {
                continue;
            };
            let Some(val_node) = arg.child_by_field_name("value") else {
                continue;
            };
            let key = node_text_trimmed(key_node, src);
            match key {
                "name" => {
                    if let Some(s) = extract_string_literal(val_node, src) {
                        target_name = Some(s);
                    }
                }
                "deps" | "runtime_deps" | "exports" | "implementation_deps" | "proc_macro_deps" => {
                    collect_string_literals(val_node, src, &mut deps);
                }
                "srcs" | "hdrs" | "data" => {
                    collect_string_literals(val_node, src, &mut srcs);
                }
                _ => {}
            }
        }
    }

    if let Some(name) = target_name {
        let mut anns = vec![make_tag_ann(arena, span, "bazel:target", &[callee])];
        if !deps.is_empty() {
            anns.push(make_tag_ann(arena, span, "bazel:deps", &deps));
        }
        if !srcs.is_empty() {
            anns.push(make_tag_ann(arena, span, "bazel:srcs", &srcs));
        }
        let off = subslice_offset(src, name);
        let annotations = arena.push_children(&anns);
        let tid = arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Struct,
                name: SourceSlice::new(off, off + name.len()),
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                base_types: NodeRange::EMPTY,
                members: NodeRange::EMPTY,
            },
        );
        arena.set_parents(annotations, tid);
        out.push(tid);
    }
}

fn extract_string_literal<'a>(node: Node<'_>, src: &'a str) -> Option<&'a str> {
    if is_kind(node, STARLARK_KINDS.string) {
        let raw = node_text_trimmed(node, src);
        let stripped = raw
            .trim_start_matches(['r', 'b', 'f', 'u'])
            .trim_matches('"')
            .trim_matches('\'');
        if !stripped.is_empty() {
            return Some(stripped);
        }
    }
    None
}

fn collect_string_literals<'a>(node: Node<'_>, src: &'a str, out: &mut Vec<&'a str>) {
    if let Some(s) = extract_string_literal(node, src) {
        out.push(s);
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_string_literals(child, src, out);
    }
}
