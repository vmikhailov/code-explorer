//! Typed `u16 kind_id` Tree-sitter TypeScript/TSX/JavaScript CST -> [`UastArena`] converter.
//!
//! Lowers TS/TSX/JS function/method/arrow bodies into language-agnostic UAST nodes so
//! `ce_uast::enricher::analyze_function_body_scopes` computes `Scope`, `Complexity`,
//! `EmptyCatch`, `MagicNumber`, and `LinearScanInLoop` identically to C#.

use ce_parsers_shared::{first_child_of_kind_id, node_text_trimmed, ts_node_slice, ts_node_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, LiteralSyntaxKind,
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode, SourceSlice,
    SyntaxListKind, SyntaxModifiers, TypeSyntaxKind, UastArena,
};
use tree_sitter::Node;

use super::kinds::TsKinds;

#[inline]
fn is_kind(nid: u16, target: u16) -> bool {
    target != 0 && nid == target
}

#[inline]
fn extract_ts_decl_modifiers(node: Node<'_>, source: &str, k: &TsKinds) -> SyntaxModifiers {
    let mut mods = ce_parsers_shared::extract_uast_modifiers(node, source);
    if let Some(parent) = node.parent()
        && is_kind(parent.kind_id(), k.export_statement)
    {
        mods.insert(SyntaxModifiers::EXPORT);
    }
    mods
}

/// Converts a full TypeScript/TSX/JavaScript file CST (`program`) into `arena` and returns its root `NodeId`.
pub(crate) fn convert_ts_file_to_uast(
    arena: &mut UastArena,
    root: Node<'_>,
    source: &str,
    k: &TsKinds,
) -> NodeId {
    convert_file_node(arena, root, source, k)
}

fn convert_file_node(
    arena: &mut UastArena,
    node: Node<'_>,
    source: &str,
    k: &TsKinds,
) -> NodeId {
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if is_kind(nid, k.module) || is_kind(nid, k.internal_module) {
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_ident_child(node, k));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::NamespaceDeclaration {
                name,
                modifiers: extract_ts_decl_modifiers(node, source, k),
                is_file_scoped: false,
                children,
            },
        );
    }

    if is_kind(nid, k.import_statement) || is_kind(nid, k.export_statement) {
        let is_reexport = is_kind(nid, k.export_statement);
        let alias = node
            .child_by_field_name("alias")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let imp_source = node
            .child_by_field_name("source")
            .or_else(|| first_child_of_kind_id(node, k.string))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let specifiers = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: imp_source,
                alias,
                modifiers: ce_parsers_shared::extract_uast_modifiers(node, source),
                is_wildcard: false,
                is_reexport,
                specifiers,
            },
        );
    }

    if is_kind(nid, k.class_declaration)
        || is_kind(nid, k.abstract_class_declaration)
        || is_kind(nid, k.class_expr)
        || is_kind(nid, k.interface_declaration)
        || is_kind(nid, k.enum_declaration)
        || is_kind(nid, k.type_alias_declaration)
    {
        let kind = if is_kind(nid, k.interface_declaration) {
            TypeSyntaxKind::Interface
        } else if is_kind(nid, k.enum_declaration) {
            TypeSyntaxKind::Enum
        } else if is_kind(nid, k.type_alias_declaration) {
            TypeSyntaxKind::TypeAlias
        } else {
            TypeSyntaxKind::Class
        };
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_ident_child(node, k));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let mut member_ids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    member_ids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let members = arena.push_children(&member_ids);
        return arena.alloc(
            span,
            NodePayload::TypeDeclaration {
                kind,
                name,
                modifiers: extract_ts_decl_modifiers(node, source, k),
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members,
            },
        );
    }

    if is_kind(nid, k.function_declaration)
        || is_kind(nid, k.generator_function_declaration)
        || is_kind(nid, k.method_definition)
        || is_kind(nid, k.method_signature)
    {
        let kind = if is_kind(nid, k.method_definition) || is_kind(nid, k.method_signature) {
            FunctionSyntaxKind::Method
        } else {
            FunctionSyntaxKind::Function
        };
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_ident_child(node, k));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        let body = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        };
        return arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind,
                name,
                receiver_type: SourceSlice::EMPTY,
                modifiers: extract_ts_decl_modifiers(node, source, k),
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body,
            },
        );
    }

    if is_kind(nid, k.public_field_definition)
        || is_kind(nid, k.property_definition)
        || is_kind(nid, k.property_signature)
        || is_kind(nid, k.enum_assignment)
    {
        let kind = if is_kind(nid, k.property_signature) {
            MemberSyntaxKind::Property
        } else if is_kind(nid, k.enum_assignment) {
            MemberSyntaxKind::EnumMember
        } else {
            MemberSyntaxKind::Field
        };
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_ident_child(node, k));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        let init = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        };
        return arena.alloc(
            span,
            NodePayload::MemberDeclaration {
                kind,
                name,
                modifiers: extract_ts_decl_modifiers(node, source, k),
                type_ref: None,
                initializer: init,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(nid, k.required_parameter)
        || is_kind(nid, k.optional_parameter)
        || is_kind(nid, k.rest_pattern)
    {
        let passing_mode = if is_kind(nid, k.rest_pattern) {
            ParameterPassingMode::VariadicArgs
        } else {
            ParameterPassingMode::Value
        };
        let name_node = node
            .child_by_field_name("name")
            .or_else(|| first_ident_child(node, k));
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        let default_value = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        };
        return arena.alloc(
            span,
            NodePayload::ParameterDeclaration {
                name,
                modifiers: ce_parsers_shared::extract_uast_modifiers(node, source),
                passing_mode,
                type_ref: None,
                default_value,
                pattern: None,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if is_kind(nid, k.variable_declarator) {
        let name_node = node.child_by_field_name("name");
        let name = name_node.map(ts_node_slice).unwrap_or(SourceSlice::EMPTY);
        let mut var_mods = SyntaxModifiers::NONE;
        if let Some(parent) = node.parent()
            && is_kind(parent.kind_id(), k.lexical_declaration)
            && node_text_trimmed(parent, source).starts_with("const")
        {
            var_mods.insert(SyntaxModifiers::CONST);
        }
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        let init = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::Initializer,
                    items,
                },
            ))
        };
        return arena.alloc(
            span,
            NodePayload::VariableDeclaration {
                name,
                modifiers: var_mods,
                is_global: false,
                type_ref: None,
                initializer: init,
            },
        );
    }

    if is_kind(nid, k.assignment_expression) {
        let left = node
            .child_by_field_name("left")
            .map(|c| convert_file_node(arena, c, source, k));
        let right = node
            .child_by_field_name("right")
            .map(|c| convert_file_node(arena, c, source, k));
        let operator = node
            .child_by_field_name("operator")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        return arena.alloc(
            span,
            NodePayload::AssignmentExpression {
                operator,
                left,
                right,
            },
        );
    }

    if is_kind(nid, k.decorator) {
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_ident_child(node, k))
            .map(ts_node_slice)
            .or_else(|| {
                let call = first_child_of_kind_id(node, k.call_expression)?;
                let func = call.child_by_field_name("function")?;
                if is_kind(func.kind_id(), k.member_expression) {
                    func.child_by_field_name("property").map(ts_node_slice)
                } else if func.end_byte().saturating_sub(func.start_byte()) <= 128 {
                    Some(ts_node_slice(func))
                } else {
                    None
                }
            })
            .unwrap_or(SourceSlice::EMPTY);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let arguments = arena.push_children(&kids);
        return arena.alloc(span, NodePayload::Annotation { name, arguments });
    }

    if is_kind(nid, k.call_expression) || is_kind(nid, k.new_expression) {
        let call_kind = if is_kind(nid, k.new_expression) {
            CallSyntaxKind::Constructor
        } else {
            CallSyntaxKind::Method
        };
        let fn_node = node
            .child_by_field_name("function")
            .or_else(|| node.child_by_field_name("constructor"));
        let (receiver, method) = if let Some(func) = fn_node {
            if is_kind(func.kind_id(), k.member_expression) {
                let recv = func
                    .child_by_field_name("object")
                    .filter(|o| {
                        !is_kind(o.kind_id(), k.non_null_expression)
                            && o.kind() != "meta_property"
                    })
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                let meth = func
                    .child_by_field_name("property")
                    .map(ts_node_slice)
                    .unwrap_or(SourceSlice::EMPTY);
                (recv, meth)
            } else if func.end_byte().saturating_sub(func.start_byte()) <= 128 {
                (SourceSlice::EMPTY, ts_node_slice(func))
            } else {
                (SourceSlice::EMPTY, SourceSlice::EMPTY)
            }
        } else {
            (SourceSlice::EMPTY, SourceSlice::EMPTY)
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let arguments = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::CallExpression {
                kind: call_kind,
                semantics: CallValueSemantics::None,
                callee: None,
                receiver,
                method,
                arguments,
            },
        );
    }

    if is_kind(nid, k.arrow_function)
        || is_kind(nid, k.function_expression)
        || is_kind(nid, k.function_kw_node)
        || is_kind(nid, k.generator_function)
    {
        let mut is_async = false;
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if !c.is_named() {
                    if node_text_trimmed(c, source) == "async" {
                        is_async = true;
                    }
                } else {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let parameters = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async,
                parameters,
                body: None,
            },
        );
    }

    if is_kind(nid, k.return_statement) || is_kind(nid, k.yield_expression) {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let val = if kids.len() == 1 {
            Some(kids[0])
        } else if !kids.is_empty() {
            let items = arena.push_children(&kids);
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        } else {
            None
        };
        return arena.alloc(span, NodePayload::ReturnStatement { expression: val });
    }

    if is_kind(nid, k.if_statement)
        || is_kind(nid, k.switch_statement)
        || is_kind(nid, k.for_statement)
        || is_kind(nid, k.for_in_statement)
        || is_kind(nid, k.while_statement)
        || is_kind(nid, k.do_statement)
        || is_kind(nid, k.try_statement)
        || is_kind(nid, k.with_statement)
        || is_kind(nid, k.throw_statement)
        || is_kind(nid, k.break_statement)
        || is_kind(nid, k.continue_statement)
        || is_kind(nid, k.empty_statement)
        || is_kind(nid, k.expression_statement)
    {
        let cf_kind = if is_kind(nid, k.if_statement) {
            ControlFlowKind::If
        } else if is_kind(nid, k.switch_statement) {
            ControlFlowKind::Switch
        } else if is_kind(nid, k.for_statement)
            || is_kind(nid, k.for_in_statement)
            || is_kind(nid, k.while_statement)
            || is_kind(nid, k.do_statement)
        {
            ControlFlowKind::Loop
        } else if is_kind(nid, k.try_statement) {
            ControlFlowKind::Try
        } else if is_kind(nid, k.with_statement) {
            ControlFlowKind::Using
        } else if is_kind(nid, k.throw_statement) {
            ControlFlowKind::Throw
        } else if is_kind(nid, k.break_statement) || is_kind(nid, k.continue_statement) {
            ControlFlowKind::Branch
        } else if is_kind(nid, k.empty_statement) {
            ControlFlowKind::NoOp
        } else {
            ControlFlowKind::Expression
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let children = arena.push_children(&kids);
        return arena.alloc(
            span,
            NodePayload::ControlFlowStatement {
                kind: cf_kind,
                is_async: false,
                condition: None,
                body: None,
                else_branch: None,
                catches: NodeRange::EMPTY,
                finally_block: None,
                children,
            },
        );
    }

    if is_kind(nid, k.catch_clause) {
        let exception_type = node
            .child_by_field_name("type")
            .and_then(|ta| ta.named_child(0))
            .or_else(|| node.child_by_field_name("parameter"))
            .or_else(|| first_ident_child(node, k))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        let body = if items.is_empty() {
            None
        } else {
            Some(arena.alloc(
                span,
                NodePayload::SyntaxList {
                    kind: SyntaxListKind::General,
                    items,
                },
            ))
        };
        return arena.alloc(
            span,
            NodePayload::CatchClause {
                exception_type,
                binding: SourceSlice::EMPTY,
                body,
            },
        );
    }

    if is_kind(nid, k.string)
        || is_kind(nid, k.string_fragment)
        || is_kind(nid, k.escape_sequence)
        || is_kind(nid, k.number)
        || is_kind(nid, k.true_lit)
        || is_kind(nid, k.false_lit)
        || is_kind(nid, k.null_lit)
        || is_kind(nid, k.undefined_lit)
        || is_kind(nid, k.regex)
    {
        let lit_kind = if is_kind(nid, k.number) {
            LiteralSyntaxKind::Integer
        } else if is_kind(nid, k.true_lit) || is_kind(nid, k.false_lit) {
            LiteralSyntaxKind::Boolean
        } else if is_kind(nid, k.null_lit) || is_kind(nid, k.undefined_lit) {
            LiteralSyntaxKind::Null
        } else if is_kind(nid, k.regex) {
            LiteralSyntaxKind::Regex
        } else {
            LiteralSyntaxKind::String
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source, k));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let lit_id = arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: lit_kind,
                value: ts_node_slice(node),
            },
        );
        if kids.is_empty() {
            return lit_id;
        }
        let mut all = Vec::with_capacity(1 + kids.len());
        all.push(lit_id);
        all.extend(kids);
        let items = arena.push_children(&all);
        return arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        );
    }

    // Transparent container: recurse into all named children.
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                kids.push(convert_file_node(arena, c, source, k));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let items = arena.push_children(&kids);
    arena.alloc(
        span,
        NodePayload::SyntaxList {
            kind: SyntaxListKind::General,
            items,
        },
    )
}

fn first_ident_child<'a>(node: Node<'a>, k: &TsKinds) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if is_kind(cid, k.identifier)
                || is_kind(cid, k.type_identifier)
                || is_kind(cid, k.property_identifier)
                || is_kind(cid, k.private_property_identifier)
                || is_kind(cid, k.shorthand_property_identifier)
                || is_kind(cid, k.shorthand_property_identifier_pattern)
                || is_kind(cid, k.this_kw)
                || is_kind(cid, k.super_kw)
            {
                return Some(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

mod body;
pub(crate) use body::convert_ts_body_to_uast;
