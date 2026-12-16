//! Pure UAST CMake file parser (`CMakeLists.txt`, `*.cmake`) powered by `tree-sitter-cmake`.

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, first_child_of_kind_id,
    is_kind, node_text_trimmed, parse_tree, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, ParameterPassingMode, SourceSlice, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

pub const ID: ParserId = ParserId("cmake");

static CMAKE_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_cmake::LANGUAGE.into());

define_node_kinds! {
    struct CmakeKinds {
        argument => "argument",
        argument_list => "argument_list",
        body => "body",
        function_command => "function_command",
        function_def => "function_def",
        identifier => "identifier",
        macro_command => "macro_command",
        macro_def => "macro_def",
        normal_command => "normal_command",
    }
}

static CMAKE_KINDS: LazyLock<CmakeKinds> =
    LazyLock::new(|| CmakeKinds::from_language(&CMAKE_LANGUAGE));

#[derive(Debug, Default, Clone, Copy)]
pub struct CmakeParser;

impl FileParser for CmakeParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["cmake"]
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &["CMakeLists.txt"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let tree = parse_tree(&CMAKE_LANGUAGE, ctx.source, "cmake")?;
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));
        let root = lower_root(&mut arena, tree.root_node(), ctx.source);
        Ok((arena, root))
    }
}

fn lower_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    collect_cmake_nodes(arena, root, source, &mut kids);
    let children = arena.push_children(&kids);
    let doc = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    doc
}

fn collect_cmake_nodes(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<NodeId>,
) {
    let k = &*CMAKE_KINDS;
    let mut cursor = node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let c = cursor.node();
        if is_kind(c, k.normal_command) {
            if let Some(id) = lower_normal_command(arena, c, source, k) {
                out.push(id);
            }
        } else if is_kind(c, k.function_def) {
            if let Some(id) = lower_fn_or_macro(arena, c, k.function_command, FunctionSyntaxKind::Function, source, k) {
                out.push(id);
            }
        } else if is_kind(c, k.macro_def) {
            if let Some(id) = lower_fn_or_macro(arena, c, k.macro_command, FunctionSyntaxKind::Macro, source, k) {
                out.push(id);
            }
        } else if c.is_named() {
            collect_cmake_nodes(arena, c, source, out);
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn lower_fn_or_macro(
    arena: &mut UastArena,
    node: Node<'_>,
    header_kid: u16,
    fn_kind: FunctionSyntaxKind,
    source: &str,
    k: &CmakeKinds,
) -> Option<NodeId> {
    let header = first_child_of_kind_id(node, header_kid)?;
    let arg_nodes = collect_arg_nodes(header, k);
    let first = *arg_nodes.first()?;
    let name = strip_quotes_slice(first, source);

    let mut params = Vec::new();
    for &arg in arg_nodes.iter().skip(1) {
        params.push(arena.alloc(
            ts_node_span(arg),
            NodePayload::ParameterDeclaration {
                name: strip_quotes_slice(arg, source),
                modifiers: SyntaxModifiers::NONE,
                passing_mode: ParameterPassingMode::Value,
                type_ref: None,
                default_value: None,
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        ));
    }
    let parameters = arena.push_children(&params);

    let body = first_child_of_kind_id(node, k.body).map(|b| {
        let mut stmts = Vec::new();
        collect_cmake_nodes(arena, b, source, &mut stmts);
        let statements = arena.push_children(&stmts);
        arena.alloc(
            ts_node_span(b),
            NodePayload::BlockStatement {
                statements,
                has_comment: false,
            },
        )
    });

    let fn_id = arena.alloc(
        ts_node_span(node),
        NodePayload::FunctionDeclaration {
            kind: fn_kind,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters,
            return_type: None,
            body,
        },
    );
    arena.set_parents(parameters, fn_id);
    if let Some(b) = body {
        arena.set_parent(b, fn_id);
    }
    Some(fn_id)
}

fn lower_normal_command(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &CmakeKinds,
) -> Option<NodeId> {
    let ident = first_child_of_kind_id(node, k.identifier)?;
    let cmd_raw = node_text_trimmed(ident, source);
    let cmd_low = cmd_raw.to_ascii_lowercase();
    let arg_nodes = collect_arg_nodes(node, k);
    let span = ts_node_span(node);

    match cmd_low.as_str() {
        "project" | "add_executable" | "add_library" | "add_custom_target" => {
            let first = *arg_nodes.first()?;
            let name = strip_quotes_slice(first, source);
            let ann_label = match cmd_low.as_str() {
                "project" => "cmake:project",
                "add_executable" => "cmake:executable",
                "add_library" => "cmake:library",
                _ => "cmake:custom_target",
            };
            let mut ann_args = Vec::new();
            for &arg in arg_nodes.iter().skip(1) {
                let lit = arena.alloc(
                    ts_node_span(arg),
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: strip_quotes_slice(arg, source),
                    },
                );
                ann_args.push(arena.alloc(
                    ts_node_span(arg),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(lit),
                    },
                ));
            }
            let ann_arg_range = arena.push_children(&ann_args);
            let ann_name = arena.intern_str(ann_label);
            let ann = arena.alloc(
                ts_node_span(ident),
                NodePayload::Annotation {
                    name: ann_name,
                    arguments: ann_arg_range,
                },
            );
            let annotations = arena.push_children(&[ann]);
            Some(arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::ObjectSingleton,
                    name,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members: NodeRange::EMPTY,
                },
            ))
        }
        "add_subdirectory" | "include" => {
            let first = *arg_nodes.first()?;
            let target = strip_quotes_slice(first, source);
            Some(arena.alloc(
                span,
                NodePayload::ImportDeclaration {
                    source: target,
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ))
        }
        _ => {
            let mut args = Vec::new();
            for &arg in &arg_nodes {
                let lit = arena.alloc(
                    ts_node_span(arg),
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: strip_quotes_slice(arg, source),
                    },
                );
                args.push(arena.alloc(
                    ts_node_span(arg),
                    NodePayload::Argument {
                        name: SourceSlice::EMPTY,
                        expression: Some(lit),
                    },
                ));
            }
            let arguments = arena.push_children(&args);
            Some(arena.alloc(
                span,
                NodePayload::CallExpression {
                    kind: CallSyntaxKind::Function,
                    semantics: CallValueSemantics::None,
                    callee: None,
                    receiver: SourceSlice::EMPTY,
                    method: ts_node_slice(ident),
                    arguments,
                },
            ))
        }
    }
}

fn collect_arg_nodes<'a>(node: Node<'a>, k: &CmakeKinds) -> Vec<Node<'a>> {
    let mut out = Vec::new();
    let Some(arg_list) = first_child_of_kind_id(node, k.argument_list) else {
        return out;
    };
    let mut cursor = arg_list.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.argument) {
                out.push(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

fn strip_quotes_slice(node: Node<'_>, source: &str) -> SourceSlice {
    let s = node.start_byte();
    let e = node.end_byte();
    let raw = source.get(s..e).unwrap_or("");
    let start_trim = if raw.starts_with('"') || raw.starts_with('\'') {
        1
    } else {
        0
    };
    let end_trim = if raw.ends_with('"') || raw.ends_with('\'') {
        1
    } else {
        0
    };
    if s + start_trim < e.saturating_sub(end_trim) {
        SourceSlice::new(s + start_trim, e - end_trim)
    } else {
        ts_node_slice(node)
    }
}
