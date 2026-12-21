//! Pure UAST Shell script parser — Bash (`.sh`, `.bash`, `.zsh`), PowerShell
//! (`.ps1`, `.psm1`, `.psd1`), and Windows Batch (`.bat`, `.cmd`).
//!
//! Lowers function definitions (`FunctionDeclaration`), script/module includes
//! (`ImportDeclaration`), variable assignments (`VariableDeclaration`), and command
//! invocations (`CallExpression`) into canonical `UastArena` nodes.

use std::sync::LazyLock;

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, define_node_kinds, first_child_of_kind_id,
    line_span, node_text_trimmed, parse_tree, subslice_offset, ts_node_slice, ts_node_span,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, IdentifierRole, LiteralSyntaxKind,
    NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan, UastArena,
};
use tree_sitter::{Language, Node};

pub const ID: ParserId = ParserId("shell");

static BASH_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_bash::LANGUAGE.into());
static POWERSHELL_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_powershell::LANGUAGE.into());

define_node_kinds! {
    struct BashKinds {
        command => "command",
        function_definition => "function_definition",
        variable_assignment => "variable_assignment",
    }
}

define_node_kinds! {
    struct PsKinds {
        command => "command",
        command_elements => "command_elements",
        command_invokation_operator => "command_invokation_operator",
        command_name => "command_name",
        command_name_expr => "command_name_expr",
        function_name => "function_name",
        function_statement => "function_statement",
    }
}

static BASH_KINDS: LazyLock<BashKinds> =
    LazyLock::new(|| BashKinds::from_language(&BASH_LANGUAGE));
static PS_KINDS: LazyLock<PsKinds> =
    LazyLock::new(|| PsKinds::from_language(&POWERSHELL_LANGUAGE));

/// Pure UAST Shell parser covering Bash, Fish, PowerShell, and Windows Batch.
#[derive(Debug, Default, Clone, Copy)]
pub struct ShellParser;

impl FileParser for ShellParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[
            "sh", "bash", "zsh", "fish", "bats", "ps1", "psm1", "psd1", "bat", "cmd",
        ]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        false
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let ext = ctx
            .file_path
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));
        let mut children = Vec::new();

        let root_span = match ext.as_str() {
            "ps1" | "psm1" | "psd1" => {
                let tree = parse_tree(&POWERSHELL_LANGUAGE, ctx.source, "powershell")?;
                lower_powershell(&mut arena, tree.root_node(), ctx.source, &mut children);
                ts_node_span(tree.root_node())
            }
            "bat" | "cmd" => {
                lower_batch(&mut arena, ctx.source, &mut children);
                full_text_span(ctx.source)
            }
            "fish" => {
                lower_fish(&mut arena, ctx.source, &mut children);
                full_text_span(ctx.source)
            }
            _ => {
                let tree = parse_tree(&BASH_LANGUAGE, ctx.source, "bash")?;
                lower_bash(&mut arena, tree.root_node(), ctx.source, &mut children);
                ts_node_span(tree.root_node())
            }
        };

        let range = arena.push_children(&children);
        let doc = arena.alloc(root_span, NodePayload::Document { children: range });
        arena.set_parents(range, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

// ---------------------------------------------------------------------------
// Bash (`tree-sitter-bash`)
// ---------------------------------------------------------------------------

fn lower_bash(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let k = &*BASH_KINDS;
    let kid = node.kind_id();

    if kid == k.function_definition {
        if let Some(name_node) = node.child_by_field_name("name")
            && !node_text_trimmed(name_node, src).is_empty()
        {
            let span = ts_node_span(node);
            let body = node.child_by_field_name("body").map(|b| {
                let mut stmts = Vec::new();
                lower_bash(arena, b, src, &mut stmts);
                let srange = arena.push_children(&stmts);
                let blk = arena.alloc(
                    ts_node_span(b),
                    NodePayload::BlockStatement {
                        statements: srange,
                        has_comment: false,
                    },
                );
                arena.set_parents(srange, blk);
                blk
            });
            let fid = arena.alloc(
                span,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Function,
                    name: ts_node_slice(name_node),
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body,
                },
            );
            if let Some(b) = body {
                arena.set_parent(b, fid);
            }
            out.push(fid);
            return;
        }
    } else if kid == k.command {
        if let Some(id) = lower_bash_command(arena, node, src) {
            out.push(id);
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        lower_bash(arena, child, src, out);
    }
}

fn lower_bash_command(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*BASH_KINDS;
    let cmd_name_node = node.child_by_field_name("name")?;
    let raw_cmd = node_text_trimmed(cmd_name_node, src);
    if raw_cmd.is_empty() {
        return None;
    }
    let span = ts_node_span(node);

    let mut arg_nodes = Vec::new();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.id() == cmd_name_node.id() || child.kind_id() == k.variable_assignment {
            continue;
        }
        let unquoted = unquote(node_text_trimmed(child, src));
        if !unquoted.is_empty() {
            arg_nodes.push((child, unquoted));
        }
    }

    if raw_cmd == "sudo" && !arg_nodes.is_empty() {
        let (next_node, next_cmd) = arg_nodes.remove(0);
        let cmd_tail = next_cmd.rsplit_once('/').map(|(_, t)| t).unwrap_or(next_cmd);
        return Some(build_command_call(
            arena,
            src,
            span,
            slice_in(src, cmd_tail),
            ts_node_span(next_node),
            &arg_nodes,
        ));
    }

    if (raw_cmd == "source" || raw_cmd == ".") && !arg_nodes.is_empty() {
        let (_, target) = arg_nodes[0];
        return Some(arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: slice_in(src, target),
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
    }

    let cmd_tail = raw_cmd.rsplit_once('/').map(|(_, t)| t).unwrap_or(raw_cmd);
    Some(build_command_call(
        arena,
        src,
        span,
        slice_in(src, cmd_tail),
        ts_node_span(cmd_name_node),
        &arg_nodes,
    ))
}

// ---------------------------------------------------------------------------
// PowerShell (`tree-sitter-powershell`)
// ---------------------------------------------------------------------------

fn lower_powershell(arena: &mut UastArena, node: Node<'_>, src: &str, out: &mut Vec<NodeId>) {
    let k = &*PS_KINDS;
    let kid = node.kind_id();

    if kid == k.function_statement {
        if let Some(name_node) = first_child_of_kind_id(node, k.function_name) {
            let raw_name = node_text_trimmed(name_node, src);
            let name = raw_name.rsplit_once(':').map(|(_, n)| n).unwrap_or(raw_name);
            if !name.is_empty() {
                let span = ts_node_span(node);
                let mut stmts = Vec::new();
                let mut cursor = node.walk();
                for child in node.named_children(&mut cursor) {
                    if child.id() != name_node.id() {
                        lower_powershell(arena, child, src, &mut stmts);
                    }
                }
                let body = if stmts.is_empty() {
                    None
                } else {
                    let srange = arena.push_children(&stmts);
                    let blk = arena.alloc(
                        span,
                        NodePayload::BlockStatement {
                            statements: srange,
                            has_comment: false,
                        },
                    );
                    arena.set_parents(srange, blk);
                    Some(blk)
                };
                let fid = arena.alloc(
                    span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: slice_in(src, name),
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body,
                    },
                );
                if let Some(b) = body {
                    arena.set_parent(b, fid);
                }
                out.push(fid);
                return;
            }
        }
    } else if kid == k.command {
        if let Some(id) = lower_powershell_command(arena, node, src) {
            out.push(id);
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        lower_powershell(arena, child, src, out);
    }
}

fn lower_powershell_command(arena: &mut UastArena, node: Node<'_>, src: &str) -> Option<NodeId> {
    let k = &*PS_KINDS;
    let cmd_name_node = first_child_of_kind_id(node, k.command_name)
        .or_else(|| first_child_of_kind_id(node, k.command_name_expr))?;
    let cmd_name = unquote(node_text_trimmed(cmd_name_node, src));
    if cmd_name.is_empty() {
        return None;
    }
    let span = ts_node_span(node);

    if let Some(op) = first_child_of_kind_id(node, k.command_invokation_operator)
        && node_text_trimmed(op, src) == "."
    {
        return Some(arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: slice_in(src, cmd_name),
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
    }

    let mut arg_nodes = Vec::new();
    if let Some(elems) = first_child_of_kind_id(node, k.command_elements) {
        let mut cursor = elems.walk();
        for child in elems.named_children(&mut cursor) {
            let text = unquote(node_text_trimmed(child, src));
            if !text.is_empty() {
                arg_nodes.push((child, text));
            }
        }
    }

    if (cmd_name.eq_ignore_ascii_case("Import-Module") || cmd_name == ".")
        && let Some(&(_, target)) = arg_nodes.iter().find(|(_, a)| !a.starts_with('-'))
    {
        return Some(arena.alloc(
            span,
            NodePayload::ImportDeclaration {
                source: slice_in(src, target),
                alias: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::NONE,
                is_reexport: false,
                is_wildcard: false,
                specifiers: NodeRange::EMPTY,
            },
        ));
    }

    Some(build_command_call(
        arena,
        src,
        span,
        slice_in(src, cmd_name),
        ts_node_span(cmd_name_node),
        &arg_nodes,
    ))
}

// ---------------------------------------------------------------------------
// Windows Batch (`.bat`, `.cmd`)
// ---------------------------------------------------------------------------

fn lower_batch(arena: &mut UastArena, src: &str, out: &mut Vec<NodeId>) {
    let mut current_label: Option<(SourceSlice, TextSpan, Vec<NodeId>)> = None;

    let flush_label =
        |arena: &mut UastArena,
         cur: &mut Option<(SourceSlice, TextSpan, Vec<NodeId>)>,
         out: &mut Vec<NodeId>| {
            if let Some((name, span, stmts)) = cur.take() {
                let body = if stmts.is_empty() {
                    None
                } else {
                    let srange = arena.push_children(&stmts);
                    let blk = arena.alloc(
                        span,
                        NodePayload::BlockStatement {
                            statements: srange,
                            has_comment: false,
                        },
                    );
                    arena.set_parents(srange, blk);
                    Some(blk)
                };
                let fid = arena.alloc(
                    span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body,
                    },
                );
                if let Some(b) = body {
                    arena.set_parent(b, fid);
                }
                out.push(fid);
            }
        };

    let (body, _) = ce_parser_sdk::strip_utf8_bom(src);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("REM ")
            || trimmed.starts_with("rem ")
            || trimmed.starts_with("::")
        {
            continue;
        }
        let off = subslice_offset(src, trimmed);
        let lspan = line_span(off, off + trimmed.len(), line_idx as u32);

        if let Some(label) = trimmed.strip_prefix(':') {
            let name = label.split_whitespace().next().unwrap_or("");
            if !name.is_empty() && !name.eq_ignore_ascii_case("eof") {
                flush_label(arena, &mut current_label, out);
                current_label = Some((slice_in(src, name), lspan, Vec::new()));
            }
            continue;
        }

        let mut parts = trimmed.split_whitespace();
        let Some(cmd) = parts.next() else {
            continue;
        };
        let rest: Vec<&str> = parts.map(unquote).filter(|s| !s.is_empty()).collect();

        if cmd.eq_ignore_ascii_case("call") && !rest.is_empty() {
            let imp = arena.alloc(
                lspan,
                NodePayload::ImportDeclaration {
                    source: slice_in(src, rest[0]),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            );
            out.push(imp);
            continue;
        }

        let mut arg_ids = Vec::with_capacity(rest.len());
        for a in rest {
            let aslice = slice_in(src, a);
            let aspan = line_span(
                aslice.start as usize,
                aslice.start as usize + aslice.len as usize,
                line_idx as u32,
            );
            let lit = arena.alloc(
                aspan,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: aslice,
                },
            );
            let arg = arena.alloc(
                aspan,
                NodePayload::Argument {
                    name: SourceSlice::EMPTY,
                    expression: Some(lit),
                },
            );
            arena.set_parent(lit, arg);
            arg_ids.push(arg);
        }

        let cmd_slice = slice_in(src, cmd);
        let callee = arena.alloc(
            lspan,
            NodePayload::IdentifierExpression {
                name: cmd_slice,
                role: IdentifierRole::Symbol,
            },
        );
        let args = arena.push_children(&arg_ids);
        let call = arena.alloc(
            lspan,
            NodePayload::CallExpression {
                kind: CallSyntaxKind::Function,
                semantics: CallValueSemantics::None,
                callee: Some(callee),
                receiver: SourceSlice::EMPTY,
                method: cmd_slice,
                arguments: args,
            },
        );
        arena.set_parent(callee, call);
        arena.set_parents(args, call);

        if let Some((_, ref mut span, ref mut stmts)) = current_label {
            span.end_byte = lspan.end_byte;
            span.end_line = lspan.end_line;
            stmts.push(call);
        } else {
            out.push(call);
        }
    }

    flush_label(arena, &mut current_label, out);
}

// ---------------------------------------------------------------------------
// Fish Shell (`.fish`)
// ---------------------------------------------------------------------------

fn full_text_span(src: &str) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: src.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: src.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    }
}

fn lower_fish(arena: &mut UastArena, src: &str, out: &mut Vec<NodeId>) {
    let mut current_fn: Option<(SourceSlice, TextSpan, Vec<NodeId>)> = None;
    let mut nested_blocks: usize = 0;

    let (body, _) = ce_parser_sdk::strip_utf8_bom(src);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let off = subslice_offset(src, trimmed);
        let lspan = line_span(off, off + trimmed.len(), line_idx as u32);

        let mut parts = trimmed.split_whitespace();
        let Some(cmd) = parts.next() else {
            continue;
        };

        if cmd == "function" {
            let name = parts.find(|t| !t.starts_with('-')).map(unquote).unwrap_or("");
            if !name.is_empty() {
                flush_fish_fn(arena, &mut current_fn, out);
                nested_blocks = 0;
                current_fn = Some((slice_in(src, name), lspan, Vec::new()));
                continue;
            }
        } else if matches!(cmd, "if" | "for" | "while" | "switch" | "begin") {
            if current_fn.is_some() {
                nested_blocks += 1;
            }
            continue;
        } else if cmd == "end" {
            if nested_blocks > 0 {
                nested_blocks -= 1;
            } else if current_fn.is_some() {
                if let Some((_, ref mut span, _)) = current_fn {
                    span.end_byte = lspan.end_byte;
                    span.end_line = lspan.end_line;
                }
                flush_fish_fn(arena, &mut current_fn, out);
            }
            continue;
        } else if matches!(cmd, "else" | "case" | "return" | "break" | "continue") {
            continue;
        }

        let rest: Vec<&str> = parts.map(unquote).filter(|s| !s.is_empty()).collect();
        if (cmd == "source" || cmd == ".") && !rest.is_empty() {
            let imp = arena.alloc(
                lspan,
                NodePayload::ImportDeclaration {
                    source: slice_in(src, rest[0]),
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            );
            out.push(imp);
            continue;
        }

        let call = build_line_call(arena, src, lspan, line_idx as u32, cmd, &rest);
        if let Some((_, ref mut span, ref mut stmts)) = current_fn {
            span.end_byte = lspan.end_byte;
            span.end_line = lspan.end_line;
            stmts.push(call);
        } else {
            out.push(call);
        }
    }

    flush_fish_fn(arena, &mut current_fn, out);
}

fn flush_fish_fn(
    arena: &mut UastArena,
    cur: &mut Option<(SourceSlice, TextSpan, Vec<NodeId>)>,
    out: &mut Vec<NodeId>,
) {
    let Some((name, span, stmts)) = cur.take() else {
        return;
    };
    let body = if stmts.is_empty() {
        None
    } else {
        let srange = arena.push_children(&stmts);
        let blk = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: srange,
                has_comment: false,
            },
        );
        arena.set_parents(srange, blk);
        Some(blk)
    };
    let fid = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Function,
            name,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body,
        },
    );
    if let Some(b) = body {
        arena.set_parent(b, fid);
    }
    out.push(fid);
}

fn build_line_call(
    arena: &mut UastArena,
    src: &str,
    lspan: TextSpan,
    line_0: u32,
    cmd: &str,
    rest: &[&str],
) -> NodeId {
    let mut arg_ids = Vec::with_capacity(rest.len());
    for &a in rest {
        let aslice = slice_in(src, a);
        let aspan = line_span(
            aslice.start as usize,
            aslice.start as usize + aslice.len as usize,
            line_0,
        );
        let lit = arena.alloc(
            aspan,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: aslice,
            },
        );
        let arg = arena.alloc(
            aspan,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(lit),
            },
        );
        arena.set_parent(lit, arg);
        arg_ids.push(arg);
    }
    let cmd_slice = slice_in(src, cmd);
    let callee = arena.alloc(
        lspan,
        NodePayload::IdentifierExpression {
            name: cmd_slice,
            role: IdentifierRole::Symbol,
        },
    );
    let args = arena.push_children(&arg_ids);
    let call = arena.alloc(
        lspan,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Function,
            semantics: CallValueSemantics::None,
            callee: Some(callee),
            receiver: SourceSlice::EMPTY,
            method: cmd_slice,
            arguments: args,
        },
    );
    arena.set_parent(callee, call);
    arena.set_parents(args, call);
    call
}

fn build_command_call(
    arena: &mut UastArena,
    src: &str,
    span: TextSpan,
    cmd_slice: SourceSlice,
    cmd_span: TextSpan,
    arg_nodes: &[(Node<'_>, &str)],
) -> NodeId {
    let callee = arena.alloc(
        cmd_span,
        NodePayload::IdentifierExpression {
            name: cmd_slice,
            role: IdentifierRole::Symbol,
        },
    );
    let mut arg_ids = Vec::with_capacity(arg_nodes.len());
    for &(anode, text) in arg_nodes {
        let aspan = ts_node_span(anode);
        let lit = arena.alloc(
            aspan,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: slice_in(src, text),
            },
        );
        let arg = arena.alloc(
            aspan,
            NodePayload::Argument {
                name: SourceSlice::EMPTY,
                expression: Some(lit),
            },
        );
        arena.set_parent(lit, arg);
        arg_ids.push(arg);
    }
    let arguments = arena.push_children(&arg_ids);
    let call = arena.alloc(
        span,
        NodePayload::CallExpression {
            kind: CallSyntaxKind::Function,
            semantics: CallValueSemantics::None,
            callee: Some(callee),
            receiver: SourceSlice::EMPTY,
            method: cmd_slice,
            arguments,
        },
    );
    arena.set_parent(callee, call);
    arena.set_parents(arguments, call);
    call
}

#[inline]
fn slice_in(src: &str, sub: &str) -> SourceSlice {
    let off = subslice_offset(src, sub);
    SourceSlice::new(off, off + sub.len())
}

#[inline]
fn unquote(s: &str) -> &str {
    s.trim().trim_matches(['"', '\''])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fish_functions_imports_and_commands() {
        let src = r#"
# Fish setup script
source ./helpers.fish

function deploy_app --description "Deploy service"
    if test -n "$ENV"
        kubectl apply -f k8s/
    end
end

deploy_app
"#;
        let ctx = ParseContext::new("scripts/deploy.fish", src);
        let (arena, _root) = ShellParser.parse_to_uast(&ctx).expect("parses fish");
        assert_eq!(arena.all_imports.len(), 1);
        assert_eq!(arena.all_functions.len(), 1);
        assert!(arena.all_calls.len() >= 2);
    }
}
