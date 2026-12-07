//! Pure C# syntax helpers for extracting call arguments, decorator/attribute sites,
//! callees, and string delimiters. No framework or library knowledge belongs here;
//! all framework semantics live in [`super::libraries`] via `ExtensionRegistry`.

use super::*;

pub(super) fn collect_decorator_sites<'a>(
    decl_node: Node<'_>,
    owner_id: &str,
    target_id: &str,
    target_name: &str,
    is_type_level: bool,
    source: &'a str,
    out: &mut Vec<DecoratorSite<'a>>,
) {
    let k = kinds();
    let mut cursor = decl_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.attribute_list {
            let mut ac = child.walk();
            if ac.goto_first_child() {
                loop {
                    let attr = ac.node();
                    if attr.kind_id() == k.attribute
                        && let Some(raw_name) = child_by_field_text(attr, "name", source)
                    {
                        let (line, _) = start_position_1based(attr);
                        let args = extract_attribute_args(attr, source);
                        out.push(DecoratorSite {
                            name: raw_name,
                            args,
                            line,
                            owner_id: owner_id.to_owned(),
                            target_id: target_id.to_owned(),
                            target_name: target_name.to_owned(),
                            class_route_prefix: String::new(),
                            is_type_level,
                        });
                    }
                    if !ac.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn extract_attribute_args<'a>(attr: Node<'_>, source: &'a str) -> Vec<CallArg<'a>> {
    let k = kinds();
    let Some(arg_list) = first_child_of_kind_id(attr, k.attribute_argument_list) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut cursor = arg_list.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.attribute_argument {
                let raw = node_text_trimmed(c, source);
                let (string_value, is_numeric) = match find_argument_literal(c) {
                    Some((lit_node, LiteralKind::String)) => (
                        Some(strip_csharp_string_delimiters(node_text(lit_node, source)).to_owned()),
                        false,
                    ),
                    Some((_, LiteralKind::Number)) => (None, true),
                    None => (None, false),
                };
                out.push(CallArg {
                    raw,
                    string_value,
                    is_numeric,
                });
                if out.len() >= 4 {
                    break;
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

pub(super) fn extract_call_args<'a>(node: Node<'_>, source: &'a str) -> Vec<CallArg<'a>> {
    let k = kinds();
    let Some(args_node) = node
        .child_by_field_name("arguments")
        .or_else(|| first_child_of_kind_id(node, k.argument_list))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut cursor = args_node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.argument {
                let raw = node_text_trimmed(c, source);
                let (string_value, is_numeric) = match find_argument_literal(c) {
                    Some((lit_node, LiteralKind::String)) => (
                        Some(strip_csharp_string_delimiters(node_text(lit_node, source)).to_owned()),
                        false,
                    ),
                    Some((_, LiteralKind::Number)) => (None, true),
                    None => (None, false),
                };
                out.push(CallArg {
                    raw,
                    string_value,
                    is_numeric,
                });
                if out.len() >= 4 {
                    break;
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

pub(super) fn extract_callee<'a>(fn_expr: Node<'_>, source: &'a str) -> (Option<&'a str>, &'a str) {
    let k = kinds();
    let fid = fn_expr.kind_id();
    if fid == k.member_access_expression {
        let recv = fn_expr
            .child_by_field_name("expression")
            .map(|n| node_text_trimmed(n, source));
        let name = fn_expr
            .child_by_field_name("name")
            .map(|n| strip_generic_args(node_text_trimmed(n, source)))
            .unwrap_or("");
        (recv, name)
    } else if fid == k.identifier {
        (None, node_text_trimmed(fn_expr, source))
    } else if fid == k.generic_name {
        (
            None,
            strip_generic_args(node_text_trimmed(fn_expr, source)),
        )
    } else {
        (None, "")
    }
}

#[inline]
pub(super) fn strip_csharp_string_delimiters(raw: &str) -> &str {
    let s = raw.trim();
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        return &s[1..s.len() - 1];
    }
    let s = s.trim_start_matches(['$', '@']);
    s.trim_matches('"')
}

pub(super) fn push_u32(buf: &mut String, mut n: u32) {
    if n == 0 {
        buf.push('0');
        return;
    }
    let mut digits = [0u8; 10];
    let mut len = 0usize;
    while n > 0 {
        digits[len] = b'0' + (n % 10) as u8;
        n /= 10;
        len += 1;
    }
    for i in (0..len).rev() {
        buf.push(digits[i] as char);
    }
}
