use super::*;

pub(super) fn extract_returned_string_literal<'a>(body: Node<'_>, src: &'a str) -> Option<&'a str> {
    let k = kinds();
    let mut stack = vec![body];
    while let Some(cur) = stack.pop() {
        if cur.kind_id() == k.return_statement {
            let mut cursor = cur.walk();
            if cursor.goto_first_child() {
                loop {
                    let c = cursor.node();
                    if c.kind_id() == k.expression_list {
                        let mut ec = c.walk();
                        if ec.goto_first_child() {
                            let first = ec.node();
                            let fid = first.kind_id();
                            if fid == k.interpreted_string_literal || fid == k.raw_string_literal {
                                let raw = node_text_trimmed(first, src)
                                    .trim_matches(|ch| ch == '"' || ch == '`');
                                if !raw.is_empty() {
                                    return Some(raw);
                                }
                            }
                        }
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        } else {
            let mut cursor = cur.walk();
            if cursor.goto_first_child() {
                loop {
                    stack.push(cursor.node());
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
    }
    None
}

#[inline]
pub(super) fn is_go_test_function(name: &str) -> bool {
    (name.starts_with("Test") && name.len() > 4)
        || (name.starts_with("Benchmark") && name.len() > 9)
        || (name.starts_with("Fuzz") && name.len() > 4)
        || (name.starts_with("Example") && name.len() > 7)
}

#[inline]
pub(super) fn unquote_go_string(raw: &str) -> String {
    raw.trim_matches(|c| c == '"' || c == '`').to_owned()
}

#[inline]
pub(super) fn go_visibility(name: &str) -> &'static str {
    match name.chars().next() {
        Some(c) if c.is_uppercase() => "public",
        _ => "internal",
    }
}

pub(super) fn qualify_pkg(pkg: Option<&str>, name: &str) -> String {
    match pkg {
        Some(p) if !p.is_empty() => {
            let mut s = String::with_capacity(p.len() + 1 + name.len());
            s.push_str(p);
            s.push('.');
            s.push_str(name);
            s
        }
        _ => name.to_owned(),
    }
}

#[inline]
pub(super) fn split_dot(raw: &str) -> (Option<&str>, &str) {
    match raw.rsplit_once('.') {
        Some((q, n)) if !n.is_empty() => (Some(q), n),
        _ => (None, raw),
    }
}

pub(super) fn strip_go_type_decorations(raw: &str) -> &str {
    let s = raw.trim().trim_start_matches('*');
    match s.find('[') {
        Some(idx) => s[..idx].trim(),
        None => s,
    }
}

pub(super) fn extract_go_receiver_type<'a>(receiver: Node<'_>, src: &'a str) -> Option<&'a str> {
    let k = kinds();
    let mut cursor = receiver.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.parameter_declaration
            && let Some(t) = child.child_by_field_name("type") {
                let clean = strip_go_type_decorations(node_text_trimmed(t, src));
                if !clean.is_empty() {
                    return Some(clean);
                }
            }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    None
}

pub(super) fn count_go_params(params: Node<'_>) -> u32 {
    let k = kinds();
    let mut count = 0u32;
    let mut cursor = params.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.parameter_declaration || cid == k.variadic_parameter_declaration {
                let mut idents = 0u32;
                let mut pc = child.walk();
                if pc.goto_first_child() {
                    loop {
                        if pc.node().kind_id() == k.identifier {
                            idents += 1;
                        }
                        if !pc.goto_next_sibling() {
                            break;
                        }
                    }
                }
                count += idents.max(1);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    count
}

pub(super) fn push_u32(buf: &mut String, mut n: u32) {
    let mut digits = [0u8; 10];
    let mut i = 0;
    if n == 0 {
        buf.push('0');
        return;
    }
    while n > 0 {
        digits[i] = b'0' + (n % 10) as u8;
        n /= 10;
        i += 1;
    }
    while i > 0 {
        i -= 1;
        buf.push(digits[i] as char);
    }
}

