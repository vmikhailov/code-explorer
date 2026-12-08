//! Pure Java syntax helpers for modifiers, annotations, names, and parameter counting.
//! All framework/library semantics live in [`super::libraries`] via `ExtensionRegistry`.

use super::*;

pub(super) struct JavaModifierInfo<'a> {
    pub(super) visibility: &'static str,
    pub(super) is_static: bool,
    pub(super) is_test_method: bool,
    pub(super) annotations: Vec<&'a str>,
}

pub(super) fn inspect_java_modifiers<'a>(
    node: Node<'_>,
    src: &'a str,
    owner_id: &str,
    target_id: &str,
    target_name: &str,
    is_type_level: bool,
    decorators_out: &mut Vec<DecoratorSite<'a>>,
) -> JavaModifierInfo<'a> {
    let mut info = JavaModifierInfo {
        visibility: "internal",
        is_static: false,
        is_test_method: false,
        annotations: Vec::new(),
    };

    let k = kinds();
    let Some(mods) = first_child_of_kind_id(node, k.modifiers) else {
        return info;
    };

    let mut cursor = mods.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.kw_public {
                info.visibility = "public";
            } else if cid == k.kw_protected {
                info.visibility = "protected";
            } else if cid == k.kw_private {
                info.visibility = "private";
            } else if cid == k.kw_static {
                info.is_static = true;
            } else if cid == k.marker_annotation || cid == k.annotation {
                let raw = node_text_trimmed(child, src);
                let ann_name = child
                    .child_by_field_name("name")
                    .map(|n| node_text_trimmed(n, src))
                    .unwrap_or_else(|| raw.trim_start_matches('@'));
                let short = ann_name.rsplit('.').next().unwrap_or(ann_name);
                info.annotations.push(short);

                if matches!(
                    short,
                    "Test" | "ParameterizedTest" | "RepeatedTest" | "TestFactory" | "TestTemplate"
                ) {
                    info.is_test_method = true;
                }

                let (line, _) = start_position_1based(child);
                let args = extract_java_annotation_args(child, src);
                decorators_out.push(DecoratorSite {
                    name: short,
                    args,
                    line,
                    owner_id: owner_id.to_owned(),
                    target_id: target_id.to_owned(),
                    target_name: target_name.to_owned(),
                    class_route_prefix: String::new(),
                    is_type_level,
                });
            } else {
                let txt = node_text_trimmed(child, src);
                match txt {
                    "public" => info.visibility = "public",
                    "protected" => info.visibility = "protected",
                    "private" => info.visibility = "private",
                    "static" => info.is_static = true,
                    _ => {}
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    info
}

fn extract_java_annotation_args<'a>(ann: Node<'_>, src: &'a str) -> Vec<CallArg<'a>> {
    let Some(args) = ann.child_by_field_name("arguments") else {
        return Vec::new();
    };
    let elem_pair_id = kinds().element_value_pair;
    let mut out = Vec::new();
    let mut cursor = args.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            if child.kind_id() == elem_pair_id {
                let raw = node_text_trimmed(child, src);
                let string_value = child
                    .child_by_field_name("value")
                    .and_then(|v| first_string_literal_in(v, src))
                    .map(str::to_owned);
                out.push(CallArg {
                    raw,
                    string_value,
                    is_numeric: false,
                });
            } else if child.is_named() {
                let raw = node_text_trimmed(child, src);
                let string_value = first_string_literal_in(child, src).map(str::to_owned);
                out.push(CallArg {
                    raw,
                    string_value,
                    is_numeric: false,
                });
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    out
}

pub(super) fn first_string_literal_in<'a>(node: Node<'_>, src: &'a str) -> Option<&'a str> {
    let str_lit_id = kinds().string_literal;
    let mut stack = vec![node];
    while let Some(cur) = stack.pop() {
        if cur.kind_id() == str_lit_id {
            let txt = node_text_trimmed(cur, src);
            if txt.len() >= 6 && txt.starts_with("\"\"\"") && txt.ends_with("\"\"\"") {
                return Some(txt[3..txt.len() - 3].trim());
            }
            if txt.len() >= 2 && txt.starts_with('"') && txt.ends_with('"') {
                return Some(&txt[1..txt.len() - 1]);
            }
        }
        let mut cursor = cur.walk();
        if cursor.goto_first_child() {
            let mut children = Vec::new();
            loop {
                children.push(cursor.node());
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
            for c in children.into_iter().rev() {
                stack.push(c);
            }
        }
    }
    None
}

pub(super) fn unquote_java_string(raw: &str) -> String {
    if raw.len() >= 6 && raw.starts_with("\"\"\"") && raw.ends_with("\"\"\"") {
        raw[3..raw.len() - 3].trim().to_owned()
    } else if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        raw[1..raw.len() - 1].to_owned()
    } else {
        raw.to_owned()
    }
}

pub(super) fn join_java_name(prefix: Option<&str>, name: &str) -> String {
    match prefix {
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

pub(super) fn strip_java_generics(raw: &str) -> &str {
    match raw.find('<') {
        Some(idx) => raw[..idx].trim(),
        None => raw.trim(),
    }
}

pub(super) fn count_java_params(params: Node<'_>) -> u32 {
    let k = kinds();
    let mut count = 0u32;
    let mut cursor = params.walk();
    if cursor.goto_first_child() {
        loop {
            let cid = cursor.node().kind_id();
            if cid == k.formal_parameter || cid == k.spread_parameter {
                count += 1;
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
