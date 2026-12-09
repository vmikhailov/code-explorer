//! Tree-sitter Perl (`ts-parser-perl`) CST -> [`UastArena`] single-pass lowering.

use std::sync::LazyLock;

use ce_parser_sdk::{
    ParseResult, first_child_of_kind_id, node_text_trimmed, parse_tree, subslice_offset,
    ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, CollectionSyntaxKind, ControlFlowKind, FunctionSyntaxKind,
    IdentifierRole, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange,
    ParameterPassingMode, SourceSlice, SyntaxListKind, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};
use tree_sitter::{Language, Node};

use super::kinds::{PerlKinds, kinds};

static PERL_LANGUAGE: LazyLock<Language> = LazyLock::new(|| ts_parser_perl::LANGUAGE.into());

const PERL_PRAGMAS: &[&str] = &[
    "strict", "warnings", "utf8", "vars", "lib", "feature", "constant", "overload", "integer",
    "bytes", "locale", "open", "subs", "autodie", "mro", "re", "sigtrap", "fields",
];

pub(crate) fn parse_perl_to_uast(source: &str) -> ParseResult<(UastArena, NodeId)> {
    let tree = parse_tree(&PERL_LANGUAGE, source, "perl")?;
    let mut arena = UastArena::with_capacity((source.len() / 24).max(32));
    let root = convert_root(&mut arena, tree.root_node(), source);
    Ok((arena, root))
}

struct OpenPackage {
    span: TextSpan,
    kind: TypeSyntaxKind,
    name: SourceSlice,
    bases: Vec<NodeId>,
    members: Vec<NodeId>,
}

fn convert_root(arena: &mut UastArena, root: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let span = ts_node_span(root);
    let mut top_kids = Vec::new();
    let mut open_pkg: Option<OpenPackage> = None;

    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let cid = c.kind_id();
                if cid == k.comment || cid == k.pod {
                    // Skip top-level comments and POD blocks
                } else if cid == k.package_statement
                    || cid == k.class_statement
                    || cid == k.role_statement
                {
                    if let Some(pkg) = open_pkg.take() {
                        top_kids.push(flush_open_package(arena, pkg));
                    }
                    if first_child_of_kind_id(c, k.block).is_some() {
                        top_kids.push(convert_block_package(arena, c, source, k));
                    } else if let Some(pkg) = start_open_package(c, k) {
                        open_pkg = Some(pkg);
                    }
                } else if cid == k.use_statement {
                    if let Some(pkg) = open_pkg.as_mut() {
                        if !try_collect_use_bases(arena, c, source, k, &mut pkg.bases) {
                            convert_use_into(arena, c, source, k, &mut top_kids);
                        }
                    } else {
                        convert_use_into(arena, c, source, k, &mut top_kids);
                    }
                } else if let Some(pkg) = open_pkg.as_mut() {
                    pkg.span = merge_spans(pkg.span, ts_node_span(c));
                    convert_item_into(arena, c, source, true, &mut pkg.members);
                } else {
                    convert_item_into(arena, c, source, false, &mut top_kids);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    if let Some(pkg) = open_pkg.take() {
        top_kids.push(flush_open_package(arena, pkg));
    }

    let children = arena.push_children(&top_kids);
    let doc = arena.alloc(span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    doc
}

fn start_open_package(node: Node<'_>, k: &PerlKinds) -> Option<OpenPackage> {
    let pkg_node = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.package))?;
    let kind = if node.kind_id() == k.role_statement {
        TypeSyntaxKind::Trait
    } else {
        TypeSyntaxKind::Class
    };
    Some(OpenPackage {
        span: ts_node_span(node),
        kind,
        name: ts_node_slice(pkg_node),
        bases: Vec::new(),
        members: Vec::new(),
    })
}

fn flush_open_package(arena: &mut UastArena, pkg: OpenPackage) -> NodeId {
    let base_types = arena.push_children(&pkg.bases);
    let members = arena.push_children(&pkg.members);
    arena.alloc(
        pkg.span,
        NodePayload::TypeDeclaration {
            kind: pkg.kind,
            name: pkg.name,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types,
            members,
        },
    )
}

fn convert_block_package(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PerlKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let kind = if node.kind_id() == k.role_statement {
        TypeSyntaxKind::Trait
    } else {
        TypeSyntaxKind::Class
    };
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.package))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);

    let mut bases = Vec::new();
    let mut members = Vec::new();
    if let Some(block) = first_child_of_kind_id(node, k.block) {
        let mut cursor = block.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    let cid = c.kind_id();
                    if cid == k.comment || cid == k.pod {
                        // skip
                    } else if cid == k.use_statement {
                        if !try_collect_use_bases(arena, c, source, k, &mut bases) {
                            convert_use_into(arena, c, source, k, &mut members);
                        }
                    } else {
                        convert_item_into(arena, c, source, true, &mut members);
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    let base_types = arena.push_children(&bases);
    let member_range = arena.push_children(&members);
    arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind,
            name,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types,
            members: member_range,
        },
    )
}

fn convert_item_into(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    in_pkg: bool,
    out: &mut Vec<NodeId>,
) {
    let k = kinds();
    let nid = node.kind_id();
    if nid == k.use_statement {
        convert_use_into(arena, node, source, k, out);
        return;
    }
    if nid == k.require_expression {
        convert_require_into(arena, node, source, k, out);
        return;
    }
    if nid == k.variable_declaration && in_pkg {
        convert_pkg_vars_into(arena, node, source, k, out);
        return;
    }
    out.push(convert_node(arena, node, source, in_pkg));
}

fn convert_node(arena: &mut UastArena, node: Node<'_>, source: &str, in_pkg: bool) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.expression_statement
        && let Some(expr) = node.named_child(0)
    {
        return convert_node(arena, expr, source, in_pkg);
    }

    if nid == k.package_statement || nid == k.class_statement || nid == k.role_statement {
        return convert_block_package(arena, node, source, k);
    }

    if nid == k.subroutine_declaration_statement || nid == k.method_declaration_statement {
        return convert_sub(arena, node, source, k, in_pkg);
    }

    if nid == k.anonymous_subroutine_expression || nid == k.anonymous_method_expression {
        let params = convert_parameters(arena, node, k);
        let body = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_block(arena, b, source, k));
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async: false,
                parameters: params,
                body,
            },
        );
    }

    if nid == k.variable_declaration {
        let text = node_text_trimmed(node, source);
        let is_global = text.starts_with("our");
        let name = node
            .child_by_field_name("variable")
            .or_else(|| first_child_of_kind_id(node, k.scalar))
            .or_else(|| first_child_of_kind_id(node, k.array))
            .or_else(|| first_child_of_kind_id(node, k.hash))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mods = if is_global {
            SyntaxModifiers::PUBLIC
        } else {
            SyntaxModifiers::PRIVATE
        };
        return arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name,
                modifiers: mods,
                is_global,
                type_ref: None,
                initializer: None,
            },
        );
    }

    if nid == k.block || nid == k.block_statement {
        if let Some(inner) = first_child_of_kind_id(node, k.block) {
            return convert_block(arena, inner, source, k);
        }
        return convert_block(arena, node, source, k);
    }

    if nid == k.conditional_statement || nid == k.elsif_clause {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("block")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_block(arena, b, source, k));
        let mut alts = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.elsif_clause || cid == k.else_clause {
                    alts.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let (else_branch, extra) = if alts.len() == 1 {
            (Some(alts[0]), NodeRange::EMPTY)
        } else if !alts.is_empty() {
            (Some(alts[0]), arena.push_children(&alts[1..]))
        } else {
            (None, NodeRange::EMPTY)
        };
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::If,
                is_async: false,
                condition: cond,
                body,
                else_branch,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: extra,
            },
        );
    }

    if nid == k.else_clause
        && let Some(b) = node
            .child_by_field_name("block")
            .or_else(|| first_child_of_kind_id(node, k.block))
    {
        return convert_block(arena, b, source, k);
    }

    if nid == k.loop_statement || nid == k.for_statement || nid == k.cstyle_for_statement {
        let cond = node
            .child_by_field_name("condition")
            .or_else(|| node.child_by_field_name("list"))
            .map(|c| convert_node(arena, c, source, false));
        let body = node
            .child_by_field_name("block")
            .or_else(|| first_child_of_kind_id(node, k.block))
            .map(|b| convert_block(arena, b, source, k));
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Loop,
                is_async: false,
                condition: cond,
                body,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.try_statement {
        let body = node
            .child_by_field_name("try_block")
            .map(|b| convert_block(arena, b, source, k));
        let mut catches = Vec::new();
        if let Some(cb) = node.child_by_field_name("catch_block") {
            let binding = node
                .child_by_field_name("catch_expr")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY);
            let cbody = Some(convert_block(arena, cb, source, k));
            catches.push(arena.alloc(
                ts_node_span(cb),
                NodePayload::CatchClause {
                    exception_type: SourceSlice::EMPTY,
                    binding,
                    body: cbody,
                },
            ));
        }
        let finally_block = node
            .child_by_field_name("finally_block")
            .map(|fb| convert_block(arena, fb, source, k));
        let catch_range = arena.push_children(&catches);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: ControlFlowKind::Try,
                is_async: false,
                condition: None,
                body,
                else_branch: None,
                catches: catch_range,
                finally_block,
                children: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.return_expression {
        let expr = node.named_child(0).map(|e| convert_node(arena, e, source, false));
        return arena.alloc(span, NodePayload::ReturnStatement { expression: expr });
    }

    if nid == k.method_call_expression {
        return convert_method_call(arena, node, source, k);
    }

    if nid == k.function_call_expression
        || nid == k.ambiguous_function_call_expression
        || nid == k.func1op_call_expression
        || nid == k.func0op_call_expression
    {
        return convert_function_call(arena, node, source, k);
    }

    if nid == k.assignment_expression {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source, false));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.binary_expression
        || nid == k.equality_expression
        || nid == k.relational_expression
        || nid == k.lowprec_logical_expression
    {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_node(arena, c, source, false));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::BinaryExpression {
                operator: op,
                left,
                right,
            },
        );
    }

    if nid == k.unary_expression || nid == k.logical_not_expression {
        let op = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let operand = node
            .child_by_field_name("operand")
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::UnaryExpression {
                operator: op,
                operand,
            },
        );
    }

    if nid == k.conditional_expression {
        let cond = node
            .child_by_field_name("condition")
            .map(|c| convert_node(arena, c, source, false));
        let cons = node
            .child_by_field_name("consequent")
            .map(|c| convert_node(arena, c, source, false));
        let alt = node
            .child_by_field_name("alternative")
            .map(|c| convert_node(arena, c, source, false));
        return arena.alloc(
            span,
            NodePayload::ConditionalExpression {
                condition: cond,
                consequence: cons,
                alternative: alt,
            },
        );
    }

    if nid == k.anonymous_array_expression || nid == k.anonymous_hash_expression {
        let kind = if nid == k.anonymous_hash_expression {
            CollectionSyntaxKind::Map
        } else {
            CollectionSyntaxKind::Array
        };
        let mut elems = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    elems.push(convert_node(arena, c, source, false));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let elements = arena.push_children(&elems);
        return arena.alloc(span, NodePayload::CollectionExpression { kind, elements });
    }

    if nid == k.parenthesized_expression {
        let expr = node.named_child(0).map(|e| convert_node(arena, e, source, false));
        return arena.alloc(
            span,
            NodePayload::ParenthesizedExpression { expression: expr },
        );
    }

    if nid == k.string_literal || nid == k.interpolated_string_literal {
        let val = first_child_of_kind_id(node, k.string_content)
            .map(ts_node_slice)
            .unwrap_or_else(|| ts_node_slice(node));
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: val,
            },
        );
    }

    if nid == k.number {
        let raw = node_text_trimmed(node, source);
        let kind = if raw.contains('.') || raw.contains('e') || raw.contains('E') {
            LiteralSyntaxKind::Float
        } else {
            LiteralSyntaxKind::Integer
        };
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.boolean {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Boolean,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.undef_expression {
        return arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::Null,
                value: ts_node_slice(node),
            },
        );
    }

    if nid == k.scalar || nid == k.array || nid == k.hash || nid == k.bareword || nid == k.identifier
    {
        return arena.alloc(
            span,
            NodePayload::IdentifierExpression {
                name: ts_node_slice(node),
                role: IdentifierRole::Symbol,
            },
        );
    }

    let mut items = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment && c.kind_id() != k.pod {
                convert_item_into(arena, c, source, false, &mut items);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let range = arena.push_children(&items);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items: range,
        },
    )
}

fn try_collect_use_bases(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PerlKinds,
    bases: &mut Vec<NodeId>,
) -> bool {
    let Some(pkg_node) = node
        .child_by_field_name("module")
        .or_else(|| first_child_of_kind_id(node, k.package))
    else {
        return false;
    };
    let module = node_text_trimmed(pkg_node, source);
    if module != "base" && module != "parent" {
        return false;
    }
    let mut tokens = Vec::new();
    collect_string_or_qw_slices(k, node, source, &mut tokens);
    for (sp, slice) in tokens {
        let s = slice.as_trimmed(source);
        if !s.is_empty() && !s.starts_with('-') {
            let tr = arena.alloc(
                sp,
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: slice,
                    type_args: NodeRange::EMPTY,
                },
            );
            bases.push(arena.alloc(
                sp,
                NodePayload::BaseTypeClause {
                    type_ref: tr,
                    is_interface: false,
                },
            ));
        }
    }
    true
}

fn convert_use_into(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PerlKinds,
    out: &mut Vec<NodeId>,
) {
    let Some(pkg_node) = node
        .child_by_field_name("module")
        .or_else(|| first_child_of_kind_id(node, k.package))
    else {
        return;
    };
    let module = node_text_trimmed(pkg_node, source);
    if module.is_empty() || PERL_PRAGMAS.contains(&module) {
        return;
    }
    out.push(arena.alloc(
        ts_node_span(node),
        NodePayload::ImportDeclaration {
            source: ts_node_slice(pkg_node),
            alias: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::NONE,
            is_reexport: false,
            is_wildcard: false,
            specifiers: NodeRange::EMPTY,
        },
    ));
}

fn convert_require_into(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PerlKinds,
    out: &mut Vec<NodeId>,
) {
    if let Some(pkg) = first_child_of_kind_id(node, k.package)
        .or_else(|| first_child_of_kind_id(node, k.bareword))
    {
        out.push(arena.alloc(
            ts_node_span(node),
            NodePayload::ImportDeclaration {
                source: ts_node_slice(pkg),
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
        return;
    }
    let mut tokens = Vec::new();
    collect_string_or_qw_slices(k, node, source, &mut tokens);
    for (sp, slice) in tokens {
        out.push(arena.alloc(
            sp,
            NodePayload::ImportDeclaration {
                source: slice,
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
    }
}

fn convert_pkg_vars_into(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PerlKinds,
    out: &mut Vec<NodeId>,
) {
    let text = node_text_trimmed(node, source);
    let mods = if text.starts_with("our") {
        SyntaxModifiers::PUBLIC
    } else if text.starts_with("my") {
        SyntaxModifiers::PRIVATE
    } else {
        return;
    };
    let mut vars = Vec::new();
    collect_declared_var_nodes(k, node, &mut vars);
    for v in vars {
        out.push(arena.alloc(
            ts_node_span(v),
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Field,
                name: ts_node_slice(v),
                modifiers: mods,
                type_ref: None,
                initializer: None,
                annotations: NodeRange::EMPTY,
            },
        ));
    }
}

fn collect_declared_var_nodes<'a>(k: &PerlKinds, node: Node<'a>, out: &mut Vec<Node<'a>>) {
    let kid = node.kind_id();
    if kid == k.scalar || kid == k.array || kid == k.hash {
        out.push(node);
        return;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.assignment_expression {
                collect_declared_var_nodes(k, c, out);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn convert_sub(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PerlKinds,
    in_pkg: bool,
) -> NodeId {
    let span = ts_node_span(node);
    let name = node
        .child_by_field_name("name")
        .or_else(|| first_child_of_kind_id(node, k.bareword))
        .map(ts_node_slice)
        .unwrap_or(SourceSlice::EMPTY);
    let kind = if node.kind_id() == k.method_declaration_statement || in_pkg {
        FunctionSyntaxKind::Method
    } else {
        FunctionSyntaxKind::Function
    };
    let mods = if node.child_by_field_name("lexical").is_some() {
        SyntaxModifiers::PRIVATE
    } else {
        SyntaxModifiers::PUBLIC
    };

    let mut anns = Vec::new();
    if let Some(attrlist) = node
        .child_by_field_name("attributes")
        .or_else(|| first_child_of_kind_id(node, k.attrlist))
    {
        let mut cursor = attrlist.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.kind_id() == k.attribute {
                    let aname = first_child_of_kind_id(c, k.attribute_name)
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    let mut args = Vec::new();
                    if let Some(aval) = first_child_of_kind_id(c, k.attribute_value) {
                        let raw = node_text_trimmed(aval, source);
                        let cleaned = raw
                            .trim_matches(|ch| ch == '(' || ch == ')')
                            .trim()
                            .trim_matches(|ch| ch == '\'' || ch == '"');
                        if !cleaned.is_empty() {
                            let off = subslice_offset(source, cleaned);
                            let lit = arena.alloc(
                                ts_node_span(aval),
                                NodePayload::LiteralExpression {
                                    kind: LiteralSyntaxKind::String,
                                    value: SourceSlice::new(off, off + cleaned.len()),
                                },
                            );
                            args.push(arena.alloc(
                                ts_node_span(aval),
                                NodePayload::Argument {
                                    name: SourceSlice::EMPTY,
                                    expression: Some(lit),
                                },
                            ));
                        }
                    }
                    let arg_range = arena.push_children(&args);
                    anns.push(arena.alloc(
                        ts_node_span(c),
                        NodePayload::Annotation {
                            name: aname,
                            arguments: arg_range,
                        },
                    ));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    let annotations = arena.push_children(&anns);
    let parameters = convert_parameters(arena, node, k);
    let body = node
        .child_by_field_name("body")
        .or_else(|| first_child_of_kind_id(node, k.block))
        .map(|b| convert_block(arena, b, source, k));

    arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: mods,
            annotations,
            parameters,
            return_type: None,
            body,
        },
    )
}

fn convert_parameters(arena: &mut UastArena, fn_node: Node<'_>, k: &PerlKinds) -> NodeRange {
    let Some(sig) = first_child_of_kind_id(fn_node, k.signature) else {
        return NodeRange::EMPTY;
    };
    let mut out = Vec::new();
    let mut cursor = sig.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.mandatory_parameter
                || cid == k.optional_parameter
                || cid == k.slurpy_parameter
                || cid == k.named_parameter
            {
                let name = first_child_of_kind_id(c, k.scalar)
                    .or_else(|| first_child_of_kind_id(c, k.array))
                    .or_else(|| first_child_of_kind_id(c, k.hash))
                    .map(ts_node_slice)
                    .unwrap_or_else(|| ts_node_slice(c));
                let mode = if cid == k.slurpy_parameter {
                    ParameterPassingMode::VariadicArgs
                } else {
                    ParameterPassingMode::Value
                };
                out.push(arena.alloc(
                    ts_node_span(c),
                    NodePayload::ParameterDeclaration {
                        name,
                        modifiers: SyntaxModifiers::NONE,
                        passing_mode: mode,
                        type_ref: None,
                        default_value: None,
                        pattern: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    arena.push_children(&out)
}

fn convert_method_call(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PerlKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let invocant = node
        .child_by_field_name("invocant")
        .or_else(|| node.named_child(0));
    let method_node = node
        .child_by_field_name("method")
        .or_else(|| first_child_of_kind_id(node, k.method));
    let receiver = invocant.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let method = method_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let callee = invocant.map(|inv| convert_node(arena, inv, source, false));

    let mut args = Vec::new();
    if let Some(args_node) = node.child_by_field_name("arguments") {
        collect_perl_args(arena, args_node, source, k, &mut args);
    } else {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named()
                    && Some(c.id()) != invocant.map(|n| n.id())
                    && Some(c.id()) != method_node.map(|n| n.id())
                {
                    collect_perl_args(arena, c, source, k, &mut args);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    let arg_range = arena.push_children(&args);
    let kind = if method_node.is_some_and(|m| node_text_trimmed(m, source) == "new") {
        CallSyntaxKind::Constructor
    } else {
        CallSyntaxKind::Method
    };

    arena.alloc(
        span,
        NodePayload::CallExpression {
            kind,
            semantics: CallValueSemantics::None,
            callee,
            receiver,
            method,
            arguments: arg_range,
        },
    )
}

fn convert_function_call(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PerlKinds,
) -> NodeId {
    let span = ts_node_span(node);
    let fn_node = node
        .child_by_field_name("function")
        .or_else(|| first_child_of_kind_id(node, k.function));
    let method = fn_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
    let callee = fn_node.map(|f| convert_node(arena, f, source, false));

    let mut args = Vec::new();
    if let Some(args_node) = node.child_by_field_name("arguments") {
        collect_perl_args(arena, args_node, source, k, &mut args);
    } else {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && Some(c.id()) != fn_node.map(|n| n.id()) {
                    collect_perl_args(arena, c, source, k, &mut args);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    let arg_range = arena.push_children(&args);

    arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Function,
            semantics: CallValueSemantics::None,
            callee,
            receiver: SourceSlice::EMPTY,
            method,
            arguments: arg_range,
        },
    )
}

fn collect_perl_args(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &PerlKinds,
    out: &mut Vec<NodeId>,
) {
    let nid = node.kind_id();
    if nid == k.list_expression || nid == k.parenthesized_expression {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.comment {
                    collect_perl_args(arena, c, source, k, out);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return;
    }
    let expr = convert_node(arena, node, source, false);
    out.push(arena.alloc(
        ts_node_span(node),
        NodePayload::Argument {
            name: SourceSlice::EMPTY,
            expression: Some(expr),
        },
    ));
}

fn convert_block(arena: &mut UastArena, node: Node<'_>, source: &str, k: &PerlKinds) -> NodeId {
    let span = ts_node_span(node);
    let mut stmts = Vec::new();
    let mut has_comment = false;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if cid == k.comment {
                has_comment = true;
            } else if c.is_named() && cid != k.pod {
                convert_item_into(arena, c, source, false, &mut stmts);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let statements = arena.push_children(&stmts);
    arena.alloc(
        span,
        NodePayload::BlockStatement {
            statements,
            has_comment,
        },
    )
}

fn collect_string_or_qw_slices(
    k: &PerlKinds,
    node: Node<'_>,
    source: &str,
    out: &mut Vec<(TextSpan, SourceSlice)>,
) {
    let kid = node.kind_id();
    if kid == k.string_literal || kid == k.interpolated_string_literal {
        if let Some(content) = first_child_of_kind_id(node, k.string_content) {
            let s = node_text_trimmed(content, source);
            if !s.is_empty() {
                out.push((ts_node_span(content), ts_node_slice(content)));
            }
        } else {
            let raw = node_text_trimmed(node, source);
            let trimmed = raw
                .trim_start_matches("qq")
                .trim_start_matches('q')
                .trim()
                .trim_matches(|c| {
                    matches!(c, '\'' | '"' | '(' | ')' | '{' | '}' | '[' | ']' | '/')
                });
            if !trimmed.is_empty() {
                let off = subslice_offset(source, trimmed);
                out.push((ts_node_span(node), SourceSlice::new(off, off + trimmed.len())));
            }
        }
        return;
    }
    if kid == k.quoted_word_list {
        let raw = node_text_trimmed(node, source);
        let inner = raw
            .trim_start_matches("qw")
            .trim()
            .trim_matches(|c| {
                matches!(c, '(' | ')' | '{' | '}' | '[' | ']' | '/' | '<' | '>')
            });
        for tok in inner.split_whitespace() {
            if !tok.is_empty() {
                let off = subslice_offset(source, tok);
                out.push((ts_node_span(node), SourceSlice::new(off, off + tok.len())));
            }
        }
        return;
    }
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                collect_string_or_qw_slices(k, c, source, out);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn merge_spans(a: TextSpan, b: TextSpan) -> TextSpan {
    TextSpan {
        start_byte: a.start_byte.min(b.start_byte),
        end_byte: a.end_byte.max(b.end_byte),
        start_line: a.start_line.min(b.start_line),
        start_col: a.start_col,
        end_line: a.end_line.max(b.end_line),
        end_col: b.end_col,
    }
}
