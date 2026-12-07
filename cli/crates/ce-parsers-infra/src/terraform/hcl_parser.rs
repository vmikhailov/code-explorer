//! Recursive-descent HCL2 parser (ports `HclParser.cs`).
//!
//! Handles top-level and nested blocks, attributes, string/heredoc templates,
//! tuples, objects, list/map `for` comprehensions, function calls (including
//! provider-defined `provider::ns::fn(...)`), traversals, splats, bracket indexing,
//! and binary/ternary expressions with resilient error recovery.

use rustc_hash::FxHashSet;

use super::hcl_ast::{
    collect_expr_references, parse_heredoc_or_template, parse_string_or_template, HclAttribute,
    HclBlock, HclExpr, HclFile, HclLiteralKind, HclRefKind, DEFAULT_VIA,
};
use super::hcl_lexer::{tokenize, unquote_string, Token, TokenKind};

/// Parses HCL2 source (`.tf`, `.tofu`, `.tfvars`, `.hcl`) into an `HclFile`.
pub fn parse_hcl(source: &str) -> HclFile {
    let tokens = tokenize(source);
    let mut blocks = Vec::new();
    let mut attributes = Vec::new();
    let mut pos = 0usize;

    while pos < tokens.len() {
        if let Some((item, next_pos)) = parse_body_item(&tokens, pos) {
            match item {
                BodyItem::Block(b) => blocks.push(b),
                BodyItem::Attribute(a) => attributes.push(a),
            }
            pos = next_pos;
        } else {
            pos = skip_single_or_balanced_braces(&tokens, pos);
        }
    }

    HclFile { blocks, attributes }
}

enum BodyItem {
    Block(HclBlock),
    Attribute(HclAttribute),
}

fn parse_body_item(tokens: &[Token<'_>], pos: usize) -> Option<(BodyItem, usize)> {
    let first = *tokens.get(pos)?;

    if matches!(first.kind, TokenKind::Identifier | TokenKind::StringLiteral) {
        if let Some(second) = tokens.get(pos + 1)
            && matches!(second.kind, TokenKind::Equals | TokenKind::Colon) {
                let key_name = if first.kind == TokenKind::StringLiteral {
                    unquote_string(first.lexeme).into_owned()
                } else {
                    first.lexeme.to_owned()
                };
                if let Some((expr, mut after_expr)) = parse_expression_slice(tokens, pos + 2) {
                    if tokens
                        .get(after_expr)
                        .is_some_and(|t| t.kind == TokenKind::Comma)
                    {
                        after_expr += 1;
                    }
                    return Some((
                        BodyItem::Attribute(HclAttribute {
                            name: key_name,
                            value: expr,
                            line: first.line,
                        }),
                        after_expr,
                    ));
                }
            }

        if first.kind == TokenKind::Identifier
            && let Some((block, next_pos)) = parse_block_from_header(tokens, pos) {
                return Some((BodyItem::Block(block), next_pos));
            }
    }

    None
}

fn parse_block_from_header(tokens: &[Token<'_>], pos: usize) -> Option<(HclBlock, usize)> {
    let header_tok = *tokens.get(pos)?;
    let mut labels = Vec::new();
    let mut cur = pos + 1;
    let mut found_lbrace = false;

    while let Some(tok) = tokens.get(cur) {
        if tok.line != header_tok.line {
            return None;
        }
        match tok.kind {
            TokenKind::LBrace => {
                cur += 1;
                found_lbrace = true;
                break;
            }
            TokenKind::StringLiteral => {
                labels.push(unquote_string(tok.lexeme).into_owned());
                cur += 1;
            }
            TokenKind::Identifier => {
                labels.push(tok.lexeme.to_owned());
                cur += 1;
            }
            _ => return None,
        }
    }

    if !found_lbrace {
        return None;
    }

    let mut nested_blocks = Vec::new();
    let mut attributes = Vec::new();
    let mut end_line = header_tok.line;

    while let Some(tok) = tokens.get(cur) {
        if tok.kind == TokenKind::RBrace {
            end_line = tok.line;
            cur += 1;
            break;
        }
        if let Some((item, next_pos)) = parse_body_item(tokens, cur) {
            match item {
                BodyItem::Block(b) => nested_blocks.push(b),
                BodyItem::Attribute(a) => attributes.push(a),
            }
            cur = next_pos;
        } else {
            cur = skip_single_or_balanced_braces(tokens, cur);
        }
    }

    Some((
        HclBlock {
            header: header_tok.lexeme.to_owned(),
            labels,
            attributes,
            nested_blocks,
            start_line: header_tok.line,
            end_line,
        },
        cur,
    ))
}

/// Parses an HCL expression starting at `pos` in `tokens`.
pub fn parse_expression_slice(tokens: &[Token<'_>], pos: usize) -> Option<(HclExpr, usize)> {
    let (primary, mut cur) = parse_primary_expression(tokens, pos)?;

    let Some(next) = tokens.get(cur) else {
        return Some((primary, cur));
    };
    if !is_expression_continuation(next.kind, 0) {
        return Some((primary, cur));
    }

    let start_line = primary.line();
    let mut sub_exprs = vec![primary];
    let mut ternary_depth = 0u32;

    while let Some(tok) = tokens.get(cur) {
        if !is_expression_continuation(tok.kind, ternary_depth) {
            break;
        }

        if tok.kind == TokenKind::Ellipsis {
            cur += 1;
            continue;
        }

        if tok.kind == TokenKind::Question {
            ternary_depth += 1;
        } else if tok.kind == TokenKind::Colon && ternary_depth > 0 {
            ternary_depth -= 1;
        }

        if matches!(
            tok.kind,
            TokenKind::Operator | TokenKind::Question | TokenKind::Colon | TokenKind::FatArrow
        ) {
            cur += 1;
            if let Some((rhs, next_cur)) = parse_primary_expression(tokens, cur) {
                sub_exprs.push(rhs);
                cur = next_cur;
            }
            continue;
        }

        break;
    }

    let mut refs = Vec::new();
    for sub in &sub_exprs {
        collect_expr_references(sub, DEFAULT_VIA, &mut refs);
    }

    Some((
        HclExpr::Complex {
            sub_expressions: sub_exprs,
            extracted_references: refs,
            line: start_line,
        },
        cur,
    ))
}

fn is_expression_continuation(kind: TokenKind, ternary_depth: u32) -> bool {
    match kind {
        TokenKind::Operator | TokenKind::Question | TokenKind::FatArrow | TokenKind::Ellipsis => {
            true
        }
        TokenKind::Colon => ternary_depth > 0,
        _ => false,
    }
}

fn parse_primary_expression(tokens: &[Token<'_>], pos: usize) -> Option<(HclExpr, usize)> {
    let tok = *tokens.get(pos)?;
    match tok.kind {
        TokenKind::Operator => parse_primary_expression(tokens, pos + 1),
        TokenKind::StringLiteral => {
            let expr = parse_string_or_template(tok);
            Some(parse_postfix_continuations(expr, tokens, pos + 1))
        }
        TokenKind::HeredocLiteral => Some((parse_heredoc_or_template(tok), pos + 1)),
        TokenKind::Number => Some((
            HclExpr::Literal {
                kind: HclLiteralKind::Number,
                value: tok.lexeme.to_owned(),
                line: tok.line,
            },
            pos + 1,
        )),
        TokenKind::LBracket => {
            let (expr, next) = parse_tuple_or_for_list(tokens, pos + 1, tok.line);
            Some(parse_postfix_continuations(expr, tokens, next))
        }
        TokenKind::LBrace => {
            let (expr, next) = parse_object_or_for_map(tokens, pos + 1, tok.line);
            Some(parse_postfix_continuations(expr, tokens, next))
        }
        TokenKind::LParen => Some(parse_parenthesized_expr(tokens, pos + 1, tok.line)),
        TokenKind::Identifier => Some(parse_identifier_led_expr(tok, tokens, pos + 1)),
        _ => None,
    }
}

fn parse_identifier_led_expr(
    first: Token<'_>,
    tokens: &[Token<'_>],
    pos: usize,
) -> (HclExpr, usize) {
    let text = first.lexeme;
    let line = first.line;

    if text == "true" || text == "false" {
        return (
            HclExpr::Literal {
                kind: HclLiteralKind::Bool,
                value: text.to_owned(),
                line,
            },
            pos,
        );
    }
    if text == "null" {
        return (
            HclExpr::Literal {
                kind: HclLiteralKind::Null,
                value: text.to_owned(),
                line,
            },
            pos,
        );
    }

    // Function call `name(...)`
    if tokens
        .get(pos)
        .is_some_and(|t| t.kind == TokenKind::LParen)
    {
        let (call_expr, next) = parse_call_expr(text.to_owned(), line, tokens, pos + 1);
        return parse_postfix_continuations(call_expr, tokens, next);
    }

    // Provider-defined function call `provider::aws::arn_parse(...)`
    if tokens
        .get(pos)
        .is_some_and(|t| t.kind == TokenKind::Colon)
    {
        let mut qualified = text.to_owned();
        let mut cur_colon = pos;
        let mut has_segments = false;
        while tokens
            .get(cur_colon)
            .is_some_and(|t| t.kind == TokenKind::Colon)
            && tokens
                .get(cur_colon + 1)
                .is_some_and(|t| t.kind == TokenKind::Colon)
            && tokens
                .get(cur_colon + 2)
                .is_some_and(|t| t.kind == TokenKind::Identifier)
        {
            qualified.push_str("::");
            qualified.push_str(tokens[cur_colon + 2].lexeme);
            cur_colon += 3;
            has_segments = true;
        }
        if has_segments
            && tokens
                .get(cur_colon)
                .is_some_and(|t| t.kind == TokenKind::LParen)
        {
            let (call_expr, next) = parse_call_expr(qualified, line, tokens, cur_colon + 1);
            return parse_postfix_continuations(call_expr, tokens, next);
        }
    }

    // Traversal `a.b.c[idx].d`
    let mut parts = vec![text.to_owned()];
    let mut extra_sub_exprs = Vec::new();
    let mut cur = pos;

    while let Some(tok) = tokens.get(cur) {
        if tok.kind == TokenKind::Dot {
            if let Some(member) = tokens.get(cur + 1) {
                if matches!(member.kind, TokenKind::Identifier | TokenKind::Number) {
                    parts.push(member.lexeme.to_owned());
                    cur += 2;
                    continue;
                }
                if member.kind == TokenKind::Operator && member.lexeme == "*" {
                    cur += 2;
                    continue;
                }
            }
            break;
        }
        if tok.kind == TokenKind::LBracket {
            cur = consume_bracket_sub_expressions(tokens, cur + 1, &mut extra_sub_exprs);
            continue;
        }
        break;
    }

    let base = HclExpr::Traversal { parts, line };
    if extra_sub_exprs.is_empty() {
        return (base, cur);
    }

    let mut all_subs = Vec::with_capacity(1 + extra_sub_exprs.len());
    all_subs.push(base);
    all_subs.extend(extra_sub_exprs);
    let mut refs = Vec::new();
    for sub in &all_subs {
        collect_expr_references(sub, DEFAULT_VIA, &mut refs);
    }
    (
        HclExpr::Complex {
            sub_expressions: all_subs,
            extracted_references: refs,
            line,
        },
        cur,
    )
}

fn parse_call_expr(
    function_name: String,
    line: u32,
    tokens: &[Token<'_>],
    pos: usize,
) -> (HclExpr, usize) {
    let mut arguments = Vec::new();
    let mut cur = pos;

    while let Some(tok) = tokens.get(cur) {
        if tok.kind == TokenKind::RParen {
            cur += 1;
            break;
        }
        if matches!(tok.kind, TokenKind::Comma | TokenKind::Ellipsis) {
            cur += 1;
            continue;
        }
        if let Some((arg, next)) = parse_expression_slice(tokens, cur) {
            arguments.push(arg);
            cur = next;
        } else {
            cur = skip_single_or_balanced_parens(tokens, cur);
        }
    }

    (
        HclExpr::Call {
            function_name,
            arguments,
            line,
        },
        cur,
    )
}

fn parse_postfix_continuations(
    base: HclExpr,
    tokens: &[Token<'_>],
    pos: usize,
) -> (HclExpr, usize) {
    let mut cur = pos;
    let mut extra = Vec::new();

    while let Some(tok) = tokens.get(cur) {
        if tok.kind == TokenKind::Dot {
            if let Some(member) = tokens.get(cur + 1)
                && matches!(member.kind, TokenKind::Identifier | TokenKind::Number) {
                    cur += 2;
                    continue;
                }
            break;
        }
        if tok.kind == TokenKind::LBracket {
            cur = consume_bracket_sub_expressions(tokens, cur + 1, &mut extra);
            continue;
        }
        break;
    }

    if extra.is_empty() {
        return (base, cur);
    }

    let line = base.line();
    let mut all_subs = Vec::with_capacity(1 + extra.len());
    all_subs.push(base);
    all_subs.extend(extra);
    let mut refs = Vec::new();
    for sub in &all_subs {
        collect_expr_references(sub, DEFAULT_VIA, &mut refs);
    }
    (
        HclExpr::Complex {
            sub_expressions: all_subs,
            extracted_references: refs,
            line,
        },
        cur,
    )
}

fn consume_bracket_sub_expressions(
    tokens: &[Token<'_>],
    pos: usize,
    sink: &mut Vec<HclExpr>,
) -> usize {
    let mut cur = pos;
    let mut depth = 1u32;

    while let Some(tok) = tokens.get(cur) {
        if tok.kind == TokenKind::RBracket {
            depth -= 1;
            cur += 1;
            if depth == 0 {
                break;
            }
            continue;
        }
        if tok.kind == TokenKind::LBracket {
            depth += 1;
            cur += 1;
            continue;
        }
        if let Some((sub, next)) = parse_expression_slice(tokens, cur) {
            sink.push(sub);
            cur = next;
        } else {
            cur += 1;
        }
    }

    cur
}

fn parse_tuple_or_for_list(tokens: &[Token<'_>], pos: usize, line: u32) -> (HclExpr, usize) {
    if tokens
        .get(pos)
        .is_some_and(|t| t.kind == TokenKind::Identifier && t.lexeme == "for")
    {
        return parse_comprehension_until(tokens, pos, TokenKind::LBracket, TokenKind::RBracket, line);
    }

    let mut elements = Vec::new();
    let mut cur = pos;
    while let Some(tok) = tokens.get(cur) {
        if tok.kind == TokenKind::RBracket {
            cur += 1;
            break;
        }
        if tok.kind == TokenKind::Comma {
            cur += 1;
            continue;
        }
        if let Some((elem, next)) = parse_expression_slice(tokens, cur) {
            elements.push(elem);
            cur = next;
        } else {
            cur += 1;
        }
    }

    (HclExpr::Tuple { elements, line }, cur)
}

fn parse_object_or_for_map(tokens: &[Token<'_>], pos: usize, line: u32) -> (HclExpr, usize) {
    if tokens
        .get(pos)
        .is_some_and(|t| t.kind == TokenKind::Identifier && t.lexeme == "for")
    {
        return parse_comprehension_until(tokens, pos, TokenKind::LBrace, TokenKind::RBrace, line);
    }

    let mut entries = Vec::new();
    let mut cur = pos;

    while let Some(tok) = tokens.get(cur) {
        if tok.kind == TokenKind::RBrace {
            cur += 1;
            break;
        }
        if tok.kind == TokenKind::Comma {
            cur += 1;
            continue;
        }

        if matches!(tok.kind, TokenKind::Identifier | TokenKind::StringLiteral)
            && tokens
                .get(cur + 1)
                .is_some_and(|t| matches!(t.kind, TokenKind::Equals | TokenKind::Colon))
            && let Some((val, next)) = parse_expression_slice(tokens, cur + 2) {
                let key_name = if tok.kind == TokenKind::StringLiteral {
                    unquote_string(tok.lexeme).into_owned()
                } else {
                    tok.lexeme.to_owned()
                };
                entries.push(HclAttribute {
                    name: key_name,
                    value: val,
                    line: tok.line,
                });
                cur = next;
                continue;
            }

        if let Some((fallback, next)) = parse_expression_slice(tokens, cur) {
            if tokens
                .get(next)
                .is_some_and(|t| matches!(t.kind, TokenKind::Equals | TokenKind::Colon))
                && let Some((val, after_val)) = parse_expression_slice(tokens, next + 1) {
                    let entry_line = fallback.line();
                    let mut refs = Vec::new();
                    collect_expr_references(&fallback, DEFAULT_VIA, &mut refs);
                    collect_expr_references(&val, DEFAULT_VIA, &mut refs);
                    entries.push(HclAttribute {
                        name: String::new(),
                        value: HclExpr::Complex {
                            sub_expressions: vec![fallback, val],
                            extracted_references: refs,
                            line: entry_line,
                        },
                        line: entry_line,
                    });
                    cur = after_val;
                    continue;
                }
            let entry_line = fallback.line();
            entries.push(HclAttribute {
                name: String::new(),
                value: fallback,
                line: entry_line,
            });
            cur = next;
        } else {
            cur += 1;
        }
    }

    (HclExpr::ObjectExpr { entries, line }, cur)
}

fn parse_parenthesized_expr(tokens: &[Token<'_>], pos: usize, line: u32) -> (HclExpr, usize) {
    let mut sub_exprs = Vec::new();
    let mut cur = pos;
    let mut depth = 1u32;

    while let Some(tok) = tokens.get(cur) {
        if tok.kind == TokenKind::RParen {
            depth -= 1;
            cur += 1;
            if depth == 0 {
                break;
            }
            continue;
        }
        if tok.kind == TokenKind::LParen {
            depth += 1;
            cur += 1;
            continue;
        }
        if let Some((sub, next)) = parse_expression_slice(tokens, cur) {
            sub_exprs.push(sub);
            cur = next;
        } else {
            cur += 1;
        }
    }

    if sub_exprs.len() == 1
        && let Some(single) = sub_exprs.pop()
    {
        return parse_postfix_continuations(single, tokens, cur);
    }

    let mut refs = Vec::new();
    for sub in &sub_exprs {
        collect_expr_references(sub, DEFAULT_VIA, &mut refs);
    }
    (
        HclExpr::Complex {
            sub_expressions: sub_exprs,
            extracted_references: refs,
            line,
        },
        cur,
    )
}

fn parse_comprehension_until(
    tokens: &[Token<'_>],
    pos: usize,
    open_kind: TokenKind,
    close_kind: TokenKind,
    line: u32,
) -> (HclExpr, usize) {
    let mut sub_exprs = Vec::new();
    let mut bound_names = FxHashSet::default();
    let mut cur = pos;
    let mut depth = 1u32;
    let mut seen_in = false;

    while let Some(tok) = tokens.get(cur) {
        if tok.kind == open_kind {
            depth += 1;
            cur += 1;
            continue;
        }
        if tok.kind == close_kind {
            depth -= 1;
            cur += 1;
            if depth == 0 {
                break;
            }
            continue;
        }

        if !seen_in {
            if tok.kind == TokenKind::Identifier {
                if tok.lexeme == "in" {
                    seen_in = true;
                } else if tok.lexeme != "for" {
                    bound_names.insert(tok.lexeme.to_owned());
                }
            }
            cur += 1;
            continue;
        }

        if matches!(
            tok.kind,
            TokenKind::Colon | TokenKind::FatArrow | TokenKind::Comma | TokenKind::Ellipsis
        ) || (tok.kind == TokenKind::Identifier && tok.lexeme == "if")
        {
            cur += 1;
            continue;
        }

        if let Some((expr, next)) = parse_primary_expression(tokens, cur) {
            sub_exprs.push(expr);
            cur = next;
        } else {
            cur += 1;
        }
    }

    let mut refs = Vec::new();
    for sub in &sub_exprs {
        collect_expr_references(sub, DEFAULT_VIA, &mut refs);
    }
    if !bound_names.is_empty() {
        refs.retain(|r| !(r.kind == HclRefKind::Resource && bound_names.contains(&r.target_scope)));
    }

    (
        HclExpr::Complex {
            sub_expressions: sub_exprs,
            extracted_references: refs,
            line,
        },
        cur,
    )
}

fn skip_single_or_balanced_braces(tokens: &[Token<'_>], pos: usize) -> usize {
    let Some(tok) = tokens.get(pos) else {
        return pos;
    };
    if tok.kind == TokenKind::LBrace {
        let mut cur = pos + 1;
        let mut depth = 1u32;
        while let Some(t) = tokens.get(cur) {
            if t.kind == TokenKind::LBrace {
                depth += 1;
            } else if t.kind == TokenKind::RBrace {
                depth -= 1;
                if depth == 0 {
                    return cur + 1;
                }
            }
            cur += 1;
        }
        cur
    } else {
        pos + 1
    }
}

fn skip_single_or_balanced_parens(tokens: &[Token<'_>], pos: usize) -> usize {
    let Some(tok) = tokens.get(pos) else {
        return pos;
    };
    if tok.kind == TokenKind::LParen {
        let mut cur = pos + 1;
        let mut depth = 1u32;
        while let Some(t) = tokens.get(cur) {
            if t.kind == TokenKind::LParen {
                depth += 1;
            } else if t.kind == TokenKind::RParen {
                depth -= 1;
                if depth == 0 {
                    return cur + 1;
                }
            }
            cur += 1;
        }
        cur
    } else {
        pos + 1
    }
}
