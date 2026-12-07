//! Language-agnostic `Call`, `Instantiates`, `CallLiteral`, and `UiElement` extraction over
//! [`crate::UastArena`].

use rustc_hash::FxHashSet;

use crate::arena::UastArena;
use crate::kinds::{CallSyntaxKind, LiteralSyntaxKind};
use crate::node::NodePayload;
use crate::span::NodeId;

/// Configuration for [`extract_calls_and_literals_for_body`].
#[derive(Debug, Clone, Copy, Default)]
pub struct UastCallEnrichOptions {
    pub is_test: bool,
    pub emit_numeric_literals: bool,
}

/// An extracted call or instantiation reference (`Calls` / `Instantiates`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedCallRef {
    pub receiver: Option<String>,
    pub target: String,
    pub is_constructor: bool,
    pub line: u32,
}

/// An extracted literal passed as a call argument (`CallLiteral`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedCallLiteral {
    pub callee: String,
    pub value: String,
    pub is_numeric: bool,
    pub arg_index: usize,
    pub line: u32,
    pub col: u32,
}

/// Complete call-site extraction output for a function/method/lambda body.
#[derive(Debug, Clone, Default)]
pub struct UastCallEnrichResult {
    pub call_refs: Vec<ExtractedCallRef>,
    pub literals: Vec<ExtractedCallLiteral>,
}

/// Walks a function/method/lambda body subtree in [`UastArena`] (pruning nested named
/// `FunctionDeclaration` and `TypeDeclaration` subtrees) to extract deduplicated `Calls` /
/// `Instantiates` references, PascalCase `UiElement` component calls, and `CallLiteral`s.
pub fn extract_calls_and_literals_for_body(
    arena: &UastArena,
    body_id: NodeId,
    source: &str,
    opts: UastCallEnrichOptions,
) -> UastCallEnrichResult {
    let mut out = UastCallEnrichResult::default();
    let mut seen_calls: FxHashSet<(String, String, bool)> = FxHashSet::default();

    arena.walk_preorder_pruning(body_id, |nid| {
        let Some(node) = arena.get(nid) else {
            return false;
        };
        if nid != body_id
            && matches!(
                node.payload,
                NodePayload::FunctionDeclaration { .. } | NodePayload::TypeDeclaration { .. }
            )
        {
            return false;
        }

        match &node.payload {
            NodePayload::CallExpression {
                kind,
                receiver,
                method,
                arguments,
                ..
            } => {
                let recv = receiver.as_trimmed(source);
                let meth = method.as_trimmed(source);
                if !meth.is_empty() {
                    let is_ctor = *kind == CallSyntaxKind::Constructor;
                    let (line, _) = node.span.start_pos_1based();
                    let key = (recv.to_owned(), meth.to_owned(), is_ctor);
                    if seen_calls.insert(key) {
                        out.call_refs.push(ExtractedCallRef {
                            receiver: if recv.is_empty() {
                                None
                            } else {
                                Some(recv.to_owned())
                            },
                            target: meth.to_owned(),
                            is_constructor: is_ctor,
                            line,
                        });
                    }

                    if !opts.is_test {
                        let full_callee = if recv.is_empty() {
                            meth.to_owned()
                        } else {
                            format!("{recv}.{meth}")
                        };
                        for (arg_index, &arg_id) in arena.children_of(*arguments).iter().enumerate()
                        {
                            let Some(arg_node) = arena.get(arg_id) else {
                                continue;
                            };
                            let expr_id = match &arg_node.payload {
                                NodePayload::Argument { expression, .. } => match expression {
                                    Some(e) => *e,
                                    None => continue,
                                },
                                _ => arg_id,
                            };
                            if let Some(expr_node) = arena.get(expr_id)
                                && let NodePayload::LiteralExpression {
                                    kind: lit_kind,
                                    value,
                                } = &expr_node.payload
                            {
                                let (line, col) = expr_node.span.start_pos_1based();
                                match lit_kind {
                                    LiteralSyntaxKind::String | LiteralSyntaxKind::RawString => {
                                        let val = strip_literal_quotes(value.as_str(source));
                                        if !val.trim().is_empty() && val.len() <= 4096 {
                                            out.literals.push(ExtractedCallLiteral {
                                                callee: full_callee.clone(),
                                                value: val.to_owned(),
                                                is_numeric: false,
                                                arg_index,
                                                line,
                                                col,
                                            });
                                        }
                                    }
                                    LiteralSyntaxKind::Integer | LiteralSyntaxKind::Float
                                        if opts.emit_numeric_literals =>
                                    {
                                        let val = value.as_trimmed(source);
                                        if !val.is_empty() {
                                            out.literals.push(ExtractedCallLiteral {
                                                callee: full_callee.clone(),
                                                value: val.to_owned(),
                                                is_numeric: true,
                                                arg_index,
                                                line,
                                                col,
                                            });
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            NodePayload::UiElement { tag_name, .. } => {
                let tag = tag_name.as_trimmed(source);
                if !tag.is_empty() && tag.bytes().next().is_some_and(|b| b.is_ascii_uppercase()) {
                    let (line, _) = node.span.start_pos_1based();
                    let key = (String::new(), tag.to_owned(), false);
                    if seen_calls.insert(key) {
                        out.call_refs.push(ExtractedCallRef {
                            receiver: None,
                            target: tag.to_owned(),
                            is_constructor: false,
                            line,
                        });
                    }
                }
            }
            _ => {}
        }
        true
    });

    out
}

#[inline]
fn strip_literal_quotes(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 {
        let b = trimmed.as_bytes();
        if (b[0] == b'"' && b[b.len() - 1] == b'"')
            || (b[0] == b'\'' && b[b.len() - 1] == b'\'')
            || (b[0] == b'`' && b[b.len() - 1] == b'`')
        {
            return &trimmed[1..trimmed.len() - 1];
        }
    }
    trimmed
}
