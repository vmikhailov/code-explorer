//! Typed `u16 kind_id` Tree-sitter C# CST -> [`UastArena`] converter.
//!
//! Converts C# statement/expression bodies into language-agnostic UAST nodes so
//! `ce_uast::enricher` computes `Scope`, `Complexity`, `EmptyCatch`, `MagicNumber`,
//! and `LinearScanInLoop` identically across all languages.

use ce_parsers_shared::{
    first_child_of_kind_id, node_text, node_text_trimmed, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, ControlFlowKind, FunctionSyntaxKind, LiteralSyntaxKind,
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, ParameterPassingMode, SourceSlice,
    SyntaxListKind, SyntaxModifiers, TypeRefKind, TypeSyntaxKind, UastArena,
};
use tree_sitter::Node;

use super::kinds::kinds;

/// Converts an entire C# compilation unit CST into a full file-level [`UastArena`].
pub(crate) fn convert_csharp_file_to_uast(
    arena: &mut UastArena,
    root: Node<'_>,
    source: &str,
) -> NodeId {
    let span = ts_node_span(root);
    let mut kids = Vec::new();
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                kids.push(convert_file_node(arena, c, source));
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    let children = arena.push_children(&kids);
    arena.alloc(span, NodePayload::Document { children })
}

fn extract_csharp_modifiers(node: Node<'_>, source: &str) -> SyntaxModifiers {
    let k = kinds();
    let mut mods = SyntaxModifiers::NONE;
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.modifier {
                match node_text_trimmed(c, source) {
                    "public" => mods.insert(SyntaxModifiers::PUBLIC),
                    "private" => mods.insert(SyntaxModifiers::PRIVATE),
                    "protected" => mods.insert(SyntaxModifiers::PROTECTED),
                    "internal" => mods.insert(SyntaxModifiers::INTERNAL),
                    "static" => mods.insert(SyntaxModifiers::STATIC),
                    "abstract" => mods.insert(SyntaxModifiers::ABSTRACT),
                    "virtual" => mods.insert(SyntaxModifiers::VIRTUAL),
                    "override" => mods.insert(SyntaxModifiers::OVERRIDE),
                    "sealed" => mods.insert(SyntaxModifiers::SEALED),
                    "readonly" => mods.insert(SyntaxModifiers::READONLY),
                    "const" => mods.insert(SyntaxModifiers::CONST),
                    "async" => mods.insert(SyntaxModifiers::ASYNC),
                    "unsafe" => mods.insert(SyntaxModifiers::UNSAFE),
                    "extern" => mods.insert(SyntaxModifiers::EXTERN),
                    "partial" => mods.insert(SyntaxModifiers::PARTIAL),
                    _ => {}
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    mods
}

fn convert_file_node(arena: &mut UastArena, node: Node<'_>, source: &str) -> NodeId {
    let k = kinds();
    let nid = node.kind_id();
    let span = ts_node_span(node);

    if nid == k.namespace_declaration || nid == k.file_scoped_namespace_declaration {
        let name = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && node.child_by_field_name("name").map(|n| n.id()) != Some(c.id())
                {
                    kids.push(convert_file_node(arena, c, source));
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
                is_file_scoped: nid == k.file_scoped_namespace_declaration,
                children,
            },
        );
    }

    if nid == k.using_directive {
        let mut target = SourceSlice::EMPTY;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.qualified_name
                    || cid == k.identifier
                    || cid == k.generic_name
                    || cid == k.alias_qualified_name
                {
                    target = ts_node_slice(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        return arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: target,
                alias: SourceSlice::EMPTY,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.class_declaration
        || nid == k.interface_declaration
        || nid == k.struct_declaration
        || nid == k.record_declaration
        || nid == k.enum_declaration
        || nid == k.delegate_declaration
    {
        let kind = if nid == k.interface_declaration {
            TypeSyntaxKind::Interface
        } else if nid == k.struct_declaration {
            TypeSyntaxKind::Struct
        } else if nid == k.record_declaration {
            TypeSyntaxKind::Record
        } else if nid == k.enum_declaration {
            TypeSyntaxKind::Enum
        } else if nid == k.delegate_declaration {
            TypeSyntaxKind::TypeAlias
        } else {
            TypeSyntaxKind::Class
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let modifiers = extract_csharp_modifiers(node, source);
        let name_id = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(|n| n.id());
        let mut member_ids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.modifier && Some(c.id()) != name_id {
                    member_ids.push(convert_file_node(arena, c, source));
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
                modifiers,
                annotations: NodeRange::EMPTY,
                base_types: NodeRange::EMPTY,
                members,
            },
        );
    }

    if nid == k.method_declaration
        || nid == k.local_function_statement
        || nid == k.constructor_declaration
        || nid == k.destructor_declaration
        || nid == k.accessor_declaration
        || nid == k.operator_declaration
        || nid == k.conversion_operator_declaration
    {
        let kind = if nid == k.local_function_statement {
            FunctionSyntaxKind::Function
        } else if nid == k.constructor_declaration {
            FunctionSyntaxKind::Constructor
        } else if nid == k.destructor_declaration {
            FunctionSyntaxKind::Destructor
        } else if nid == k.accessor_declaration {
            FunctionSyntaxKind::Accessor
        } else if nid == k.operator_declaration || nid == k.conversion_operator_declaration {
            FunctionSyntaxKind::Operator
        } else {
            FunctionSyntaxKind::Method
        };
        let name = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let modifiers = extract_csharp_modifiers(node, source);
        let name_id = node
            .child_by_field_name("name")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .map(|n| n.id());
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named()
                    && c.kind_id() != k.modifier
                    && Some(c.id()) != name_id
                {
                    kids.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let items = arena.push_children(&kids);
        let body = Some(arena.alloc(
            span,
            NodePayload::SyntaxList {
                kind: SyntaxListKind::General,
                items,
            },
        ));
        return arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind,
                name,
                receiver_type: SourceSlice::EMPTY,
                modifiers,
                annotations: NodeRange::EMPTY,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body,
            },
        );
    }

    if nid == k.field_declaration
        || nid == k.property_declaration
        || nid == k.indexer_declaration
        || nid == k.event_declaration
        || nid == k.event_field_declaration
        || nid == k.enum_member_declaration
    {
        let kind = if nid == k.property_declaration || nid == k.indexer_declaration {
            MemberSyntaxKind::Property
        } else if nid == k.event_declaration || nid == k.event_field_declaration {
            MemberSyntaxKind::Event
        } else if nid == k.enum_member_declaration {
            MemberSyntaxKind::EnumMember
        } else {
            MemberSyntaxKind::Field
        };
        let name = if nid == k.indexer_declaration {
            let mut this_slice = SourceSlice::EMPTY;
            let mut c = node.walk();
            if c.goto_first_child() {
                loop {
                    let ch = c.node();
                    if !ch.is_named() && node_text_trimmed(ch, source) == "this" {
                        this_slice = ts_node_slice(ch);
                        break;
                    }
                    if !c.goto_next_sibling() {
                        break;
                    }
                }
            }
            this_slice
        } else {
            node.child_by_field_name("name")
                .map(ts_node_slice)
                .unwrap_or(SourceSlice::EMPTY)
        };
        let modifiers = extract_csharp_modifiers(node, source);
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && c.kind_id() != k.modifier {
                    kids.push(convert_file_node(arena, c, source));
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
                modifiers,
                type_ref: None,
                initializer: init,
                annotations: NodeRange::EMPTY,
            },
        );
    }

    if nid == k.parameter {
        let name = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let type_ref = node.child_by_field_name("type").map(|t| {
            arena.alloc(
                ts_node_span(t),
                NodePayload::TypeReference {
                    kind: TypeRefKind::Named,
                    name: ts_node_slice(t),
                    type_args: NodeRange::EMPTY,
                },
            )
        });
        let mut ann_ids = Vec::new();
        let mut default_val = None;
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                let cid = c.kind_id();
                if cid == k.attribute_list {
                    ann_ids.push(convert_file_node(arena, c, source));
                } else if cid != k.modifier
                    && node.child_by_field_name("name").map(|n| n.id()) != Some(c.id())
                    && node.child_by_field_name("type").map(|n| n.id()) != Some(c.id())
                    && c.is_named()
                {
                    default_val = Some(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let annotations = arena.push_children(&ann_ids);
        return arena.alloc(
            span,
            NodePayload::ParameterDeclaration {
                name,
                passing_mode: ParameterPassingMode::Value,
                type_ref,
                default_value: default_val,
                pattern: None,
                annotations,
            },
        );
    }

    if nid == k.attribute {
        let name = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        let mut args = Vec::new();
        if let Some(arg_list) = first_child_of_kind_id(node, k.attribute_argument_list) {
            args.push(convert_file_node(arena, arg_list, source));
        }
        let arguments = arena.push_children(&args);
        return arena.alloc(span, NodePayload::Annotation { name, arguments });
    }

    if nid == k.lambda_expression {
        let mut is_async = false;
        let mut param_ids = Vec::new();
        let mut body = None;
        let body_id = node.child_by_field_name("body").map(|b| b.id());
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if Some(c.id()) == body_id {
                    body = Some(convert_file_node(arena, c, source));
                } else if c.kind_id() == k.modifier || !c.is_named() {
                    if node_text_trimmed(c, source) == "async" {
                        is_async = true;
                    }
                } else if c.is_named() {
                    param_ids.push(convert_file_node(arena, c, source));
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
        let parameters = arena.push_children(&param_ids);
        return arena.alloc(
            span,
            NodePayload::LambdaExpression {
                name: SourceSlice::EMPTY,
                is_async,
                parameters,
                body,
            },
        );
    }

    if nid == k.return_statement || nid == k.yield_statement {
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source));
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

    if nid == k.if_statement
        || nid == k.for_statement
        || nid == k.foreach_statement
        || nid == k.while_statement
        || nid == k.do_statement
        || nid == k.switch_statement
        || nid == k.switch_expression
        || nid == k.try_statement
        || nid == k.using_statement
        || nid == k.lock_statement
        || nid == k.throw_statement
        || nid == k.throw_expression
        || nid == k.break_statement
        || nid == k.continue_statement
        || nid == k.goto_statement
        || nid == k.empty_statement
        || nid == k.expression_statement
    {
        let cf_kind = if nid == k.if_statement {
            ControlFlowKind::If
        } else if nid == k.switch_statement || nid == k.switch_expression {
            ControlFlowKind::Switch
        } else if nid == k.for_statement
            || nid == k.foreach_statement
            || nid == k.while_statement
            || nid == k.do_statement
        {
            ControlFlowKind::Loop
        } else if nid == k.try_statement {
            ControlFlowKind::Try
        } else if nid == k.using_statement {
            ControlFlowKind::Using
        } else if nid == k.lock_statement {
            ControlFlowKind::Lock
        } else if nid == k.throw_statement || nid == k.throw_expression {
            ControlFlowKind::Throw
        } else if nid == k.break_statement
            || nid == k.continue_statement
            || nid == k.goto_statement
        {
            ControlFlowKind::Branch
        } else if nid == k.empty_statement {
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
                    kids.push(convert_file_node(arena, c, source));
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

    if nid == k.catch_clause {
        let mut exception_type = SourceSlice::EMPTY;
        if let Some(decl) = first_child_of_kind_id(node, k.catch_declaration)
            && let Some(t) = decl.child_by_field_name("type")
        {
            exception_type = ts_node_slice(t);
        }
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source));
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

    if nid == k.invocation_expression
        || nid == k.object_creation_expression
        || nid == k.implicit_object_creation_expression
    {
        let call_kind = if nid == k.invocation_expression {
            CallSyntaxKind::Method
        } else {
            CallSyntaxKind::Constructor
        };
        let (receiver, method) = if nid == k.invocation_expression {
            if let Some(func) = node.child_by_field_name("function") {
                if func.kind_id() == k.member_access_expression || func.kind_id() == k.qualified_name
                {
                    let recv = func
                        .child_by_field_name("expression")
                        .or_else(|| func.child_by_field_name("qualifier"))
                        .map(ts_node_slice)
                        .unwrap_or(SourceSlice::EMPTY);
                    let meth = func
                        .child_by_field_name("name")
                        .map(|n| {
                            let raw = node_text(n, source);
                            if let Some(lt) = raw.find('<')
                                && lt > 0
                            {
                                SourceSlice::new(n.start_byte(), n.start_byte() + lt)
                            } else {
                                ts_node_slice(n)
                            }
                        })
                        .unwrap_or(SourceSlice::EMPTY);
                    (recv, meth)
                } else {
                    (SourceSlice::EMPTY, ts_node_slice(func))
                }
            } else {
                (SourceSlice::EMPTY, SourceSlice::EMPTY)
            }
        } else {
            let meth = node
                .child_by_field_name("type")
                .map(|t| {
                    if t.kind_id() == k.qualified_name {
                        t.child_by_field_name("name")
                            .map(|n| {
                                let raw = node_text(n, source);
                                if let Some(lt) = raw.find('<')
                                    && lt > 0
                                {
                                    SourceSlice::new(n.start_byte(), n.start_byte() + lt)
                                } else {
                                    ts_node_slice(n)
                                }
                            })
                            .unwrap_or_else(|| ts_node_slice(t))
                    } else {
                        ts_node_slice(t)
                    }
                })
                .unwrap_or(SourceSlice::EMPTY);
            (SourceSlice::EMPTY, meth)
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source));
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

    if nid == k.string_literal
        || nid == k.string_content
        || nid == k.escape_sequence
        || nid == k.verbatim_string_literal
        || nid == k.raw_string_literal
        || nid == k.character_literal
        || nid == k.integer_literal
        || nid == k.real_literal
        || nid == k.boolean_literal
        || nid == k.null_literal
    {
        let lit_kind = if nid == k.verbatim_string_literal || nid == k.raw_string_literal {
            LiteralSyntaxKind::RawString
        } else if nid == k.character_literal {
            LiteralSyntaxKind::Char
        } else if nid == k.integer_literal {
            LiteralSyntaxKind::Integer
        } else if nid == k.real_literal {
            LiteralSyntaxKind::Float
        } else if nid == k.boolean_literal {
            LiteralSyntaxKind::Boolean
        } else if nid == k.null_literal {
            LiteralSyntaxKind::Null
        } else {
            LiteralSyntaxKind::String
        };
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() {
                    kids.push(convert_file_node(arena, c, source));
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

    if nid == k.variable_declarator {
        let name = node
            .child_by_field_name("name")
            .map(ts_node_slice)
            .unwrap_or(SourceSlice::EMPTY);
        // Propagate `const` / `readonly` from enclosing `field_declaration` or `local_declaration_statement`
        let mut var_mods = SyntaxModifiers::NONE;
        if let Some(var_decl) = node.parent()
            && let Some(enclosing) = var_decl.parent()
        {
            let parent_mods = extract_csharp_modifiers(enclosing, source);
            if parent_mods.contains(SyntaxModifiers::CONST)
                || parent_mods.contains(SyntaxModifiers::READONLY)
            {
                var_mods.insert(SyntaxModifiers::CONST);
            }
        }
        let mut kids = Vec::new();
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if c.is_named() && node.child_by_field_name("name").map(|n| n.id()) != Some(c.id())
                {
                    kids.push(convert_file_node(arena, c, source));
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

    // Generic transparent container: recurse into all named children via `convert_file_node`!
    let mut kids = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                kids.push(convert_file_node(arena, c, source));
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

mod body;
pub(crate) use body::convert_csharp_body_to_uast;
