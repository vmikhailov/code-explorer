//! Pure UAST Makefile parser (`Makefile`, `GNUmakefile`, `*.mk`, `*.mak`).
//!
//! Lowers build targets (including `.PHONY` annotations and prerequisite references),
//! variable assignments, and `include` directives into canonical `UastArena` nodes.

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, first_child_of_kind_id,
    is_kind, node_text_trimmed, parse_tree, subslice_offset, ts_node_slice, ts_node_span,
};
use ce_uast::{
    FunctionSyntaxKind, IdentifierRole, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    SourceSlice, SyntaxModifiers, TextSpan, UastArena,
};
use rustc_hash::FxHashSet;
use tree_sitter::{Language, Node};

pub const ID: ParserId = ParserId("make");

static MAKE_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_make::LANGUAGE.into());

define_node_kinds! {
    struct MakeKinds {
        rule => "rule",
        variable_assignment => "variable_assignment",
        shell_assignment => "shell_assignment",
        include_directive => "include_directive",
        list => "list",
        targets => "targets",
        normal => "normal",
        prerequisites => "prerequisites",
    }
}

static MAKE_KINDS: LazyLock<MakeKinds> =
    LazyLock::new(|| MakeKinds::from_language(&MAKE_LANGUAGE));

/// Pure UAST Makefile parser (`Makefile`, `GNUmakefile`, `*.mk`, `*.mak`).
#[derive(Debug, Default, Clone, Copy)]
pub struct MakeParser;

impl FileParser for MakeParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["mk", "mak"]
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &["Makefile", "GNUmakefile", "makefile"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let tree = parse_tree(&MAKE_LANGUAGE, ctx.source, "make")?;
        let mut arena = UastArena::with_capacity((ctx.source.len() / 32).max(32));

        let mut phony_targets: FxHashSet<&str> = FxHashSet::default();
        collect_phony(tree.root_node(), ctx.source, &mut phony_targets);

        let mut children = Vec::new();
        lower_children(
            &mut arena,
            tree.root_node(),
            ctx.source,
            &phony_targets,
            &mut children,
        );

        let range = arena.push_children(&children);
        let root_span = ts_node_span(tree.root_node());
        let doc = arena.alloc(root_span, NodePayload::Document { children: range });
        arena.set_parents(range, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

fn collect_phony<'a>(node: Node<'_>, src: &'a str, out: &mut FxHashSet<&'a str>) {
    if is_kind(node, MAKE_KINDS.rule) {
        let targets = extract_rule_targets(node, src);
        if targets.contains(&".PHONY") {
            for p in extract_rule_prereqs(node, src) {
                out.insert(p);
            }
        }
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        collect_phony(child, src, out);
    }
}

fn lower_children(
    arena: &mut UastArena,
    node: Node<'_>,
    src: &str,
    phony_targets: &FxHashSet<&str>,
    out: &mut Vec<NodeId>,
) {
    let k = &*MAKE_KINDS;
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let kid = child.kind_id();
        if kid == k.rule {
            lower_rule(arena, child, src, phony_targets, out);
        } else if kid == k.variable_assignment || kid == k.shell_assignment {
            if let Some(id) = lower_variable(arena, child, src) {
                out.push(id);
            }
        } else if kid == k.include_directive {
            lower_include(arena, child, src, out);
        } else {
            lower_children(arena, child, src, phony_targets, out);
        }
    }
}

fn lower_rule(
    arena: &mut UastArena,
    node: Node<'_>,
    src: &str,
    phony_targets: &FxHashSet<&str>,
    out: &mut Vec<NodeId>,
) {
    let span = ts_node_span(node);
    let targets = extract_rule_targets(node, src);
    let prereqs = extract_rule_prereqs(node, src);

    for target in targets {
        if target.is_empty() || target.starts_with('.') {
            continue;
        }
        let target_slice = subslice_to_source_slice(src, target);

        let mut ann_ids = Vec::new();
        let target_tag = arena.intern_str("make:target");
        ann_ids.push(arena.alloc(
            span,
            NodePayload::Annotation {
                name: target_tag,
                arguments: NodeRange::EMPTY,
            },
        ));

        if phony_targets.contains(target) {
            let phony_tag = arena.intern_str("make:phony");
            ann_ids.push(arena.alloc(
                span,
                NodePayload::Annotation {
                    name: phony_tag,
                    arguments: NodeRange::EMPTY,
                },
            ));
        }

        let mut prereq_arg_nodes = Vec::new();
        for &p in &prereqs {
            if !p.is_empty() && !p.starts_with('$') {
                let p_slice = subslice_to_source_slice(src, p);
                prereq_arg_nodes.push(arena.alloc(
                    span,
                    NodePayload::IdentifierExpression {
                        name: p_slice,
                        role: IdentifierRole::Symbol,
                    },
                ));
            }
        }
        if !prereq_arg_nodes.is_empty() {
            let prereq_tag = arena.intern_str("make:prereqs");
            let args_range = arena.push_children(&prereq_arg_nodes);
            let ann = arena.alloc(
                span,
                NodePayload::Annotation {
                    name: prereq_tag,
                    arguments: args_range,
                },
            );
            arena.set_parents(args_range, ann);
            ann_ids.push(ann);
        }

        let annotations = arena.push_children(&ann_ids);
        let fn_id = arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: target_slice,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );
        arena.set_parents(annotations, fn_id);
        out.push(fn_id);
    }
}

fn lower_variable(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let name_node = node.child_by_field_name("name")?;
    let var_name = node_text_trimmed(name_node, src);
    if var_name.is_empty() {
        return None;
    }
    let span = ts_node_span(node);
    let tag = arena.intern_str("make:variable");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);
    let mem_id = arena.alloc(
        span,
        NodePayload::MemberDeclaration {
            kind: MemberSyntaxKind::Field,
            name: ts_node_slice(name_node),
            modifiers: SyntaxModifiers::PUBLIC,
            type_ref: None,
            initializer: None,
            annotations,
        },
    );
    arena.set_parents(annotations, mem_id);
    Some(mem_id)
}

fn lower_include(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let Some(list) = first_child_of_kind_id(node, MAKE_KINDS.list) else {
        return;
    };
    let span = ts_node_span(node);
    let text = node_text_trimmed(list, src);
    for path in text.split_whitespace() {
        if !path.is_empty() && !path.starts_with('$') {
            let path_slice = subslice_to_source_slice(src, path);
            out.push(arena.alloc(
                TextSpan {
                    start_byte: path_slice.start,
                    end_byte: path_slice.start + path_slice.len,
                    ..span
                },
                NodePayload::ImportDeclaration {
                    source: path_slice,
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    }
}

fn extract_rule_targets<'a>(rule: Node<'_>, src: &'a str) -> Vec<&'a str> {
    let Some(targets_node) = first_child_of_kind_id(rule, MAKE_KINDS.targets) else {
        return Vec::new();
    };
    node_text_trimmed(targets_node, src)
        .split_whitespace()
        .collect()
}

fn extract_rule_prereqs<'a>(rule: Node<'_>, src: &'a str) -> Vec<&'a str> {
    let k = &*MAKE_KINDS;
    let Some(normal) = first_child_of_kind_id(rule, k.normal)
        .or_else(|| first_child_of_kind_id(rule, k.prerequisites))
    else {
        return Vec::new();
    };
    node_text_trimmed(normal, src)
        .split_whitespace()
        .filter(|&s| s != "|")
        .collect()
}

#[inline]
fn subslice_to_source_slice(parent: &str, sub: &str) -> SourceSlice {
    let off = subslice_offset(parent, sub);
    SourceSlice::new(off, off + sub.len())
}
