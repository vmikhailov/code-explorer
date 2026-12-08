use super::*;

pub(super) fn extract_meta_db_table(meta_class: Node<'_>, src: &str) -> Option<String> {
    let k = kinds();
    let body = meta_class.child_by_field_name("body")?;
    let mut cursor = body.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        let stmt = cursor.node();
        if stmt.kind_id() == k.expression_statement
            && let Some(assign) = first_child_of_kind_id(stmt, k.assignment)
                && let (Some(left), Some(right)) = (
                    assign.child_by_field_name("left"),
                    assign.child_by_field_name("right"),
                )
                    && matches!(node_text_trimmed(left, src), "db_table" | "table")
                        && right.kind_id() == k.string
                        && let Some(val) = unquote_python_string(node_text_trimmed(right, src))
                            && !val.is_empty() {
                                return Some(val.to_owned());
                            }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    None
}

pub(super) fn collect_identifiers(node: Node<'_>, src: &str, out: &mut Vec<String>) {
    let k = kinds();
    let nid = node.kind_id();
    if nid == k.identifier {
        let t = node_text_trimmed(node, src);
        if !t.is_empty() && !out.iter().any(|x| x == t) {
            out.push(t.to_owned());
        }
    } else if nid == k.attribute {
        let t = node
            .child_by_field_name("attribute")
            .map(|a| node_text_trimmed(a, src))
            .unwrap_or_else(|| node_text_trimmed(node, src));
        if !t.is_empty() && !out.iter().any(|x| x == t) {
            out.push(t.to_owned());
        }
    } else {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                collect_identifiers(cursor.node(), src, out);
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
}

pub(super) fn unwrap_sql_text_call<'a>(call_node: Node<'_>, src: &'a str) -> Option<&'a str> {
    let func = call_node.child_by_field_name("function")?;
    let func_text = node_text_trimmed(func, src);
    let leaf = func_text.rsplit('.').next().unwrap_or(func_text);
    if matches!(leaf, "text" | "sql" | "SQL") {
        let args = call_node.child_by_field_name("arguments")?;
        return extract_first_string_arg(args, src);
    }
    None
}

pub(super) fn is_django_url_call(full_callee: &str, method: &str, has_django: bool) -> bool {
    matches!(
        full_callee,
        "django.urls.path" | "django.urls.re_path" | "django.conf.urls.url"
    ) || (has_django && matches!(method, "path" | "re_path" | "url"))
}

pub(super) fn to_snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (i, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

#[inline]
pub(super) fn python_visibility(name: &str) -> &'static str {
    if name.starts_with("__") && !name.ends_with("__") {
        "private"
    } else {
        "public"
    }
}

/// Normalizes a Python decorator text (e.g. `@dataclasses.dataclass(frozen=True)`) to its short
/// leaf identifier (`dataclass`), matching C# `PythonSyntaxConverter` + `Layer3ScopeVisibilityPass`.
#[inline]
pub(super) fn normalize_python_decorator_name(raw: &str) -> &str {
    let no_comment = raw.split('#').next().unwrap_or(raw);
    let stripped = no_comment.trim().trim_start_matches('@').trim();
    match stripped.find('(') {
        Some(idx) => {
            let without_args = stripped[..idx].trim();
            without_args
                .rsplit('.')
                .next()
                .map(str::trim)
                .unwrap_or(without_args)
        }
        None => stripped,
    }
}

/// Returns `true` if a Python module root contains any top-level executable statement
/// (assignments, calls, control flow, etc.) that warrants a synthetic `<module_init>` function,
/// matching C# `Layer3SyntacticParser.HasTopLevelCallsOrStatements`.
pub(super) fn has_python_top_level_statements(root: Node<'_>) -> bool {
    let mut cursor = root.walk();
    if !cursor.goto_first_child() {
        return false;
    }
    loop {
        let child = cursor.node();
        if child.is_named() {
            match child.kind() {
                "import_statement"
                | "import_from_statement"
                | "future_import_statement"
                | "function_definition"
                | "class_definition"
                | "comment"
                | "type_alias_statement" => {}
                "decorated_definition" => {
                    // A module-level decorator call (e.g. `@pytest.fixture(...)`) is a top-level call.
                    let mut dcur = child.walk();
                    if dcur.goto_first_child() {
                        loop {
                            let dc = dcur.node();
                            if dc.kind() == "decorator"
                                && dc.named_child(0).is_some_and(|n| n.kind() == "call")
                            {
                                return true;
                            }
                            if !dcur.goto_next_sibling() {
                                break;
                            }
                        }
                    }
                }
                "expression_statement" => {
                    // Ignore bare module docstrings (sole child is a `string` literal)
                    let is_docstring = child.named_child_count() == 1
                        && child.named_child(0).is_some_and(|c| c.kind() == "string");
                    if !is_docstring {
                        return true;
                    }
                }
                _ => return true,
            }
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    false
}

pub(super) fn join_qualified(prefix: Option<&str>, name: &str) -> String {
    match prefix {
        Some(p) if !p.is_empty() => {
            let mut out = String::with_capacity(p.len() + 1 + name.len());
            out.push_str(p);
            out.push('.');
            out.push_str(name);
            out
        }
        _ => name.to_owned(),
    }
}

#[inline]
pub(super) fn split_qualifier(raw: &str) -> (Option<&str>, &str) {
    match raw.rsplit_once('.') {
        Some((q, name)) if !name.is_empty() => (Some(q), name),
        _ => (None, raw),
    }
}

pub(super) fn count_python_params(params: Node<'_>) -> u32 {
    let k = kinds();
    let mut count = 0u32;
    let mut cursor = params.walk();
    if cursor.goto_first_child() {
        loop {
            let cid = cursor.node().kind_id();
            if cid == k.identifier
                || cid == k.typed_parameter
                || cid == k.default_parameter
                || cid == k.typed_default_parameter
                || cid == k.list_splat_pattern
                || cid == k.dictionary_splat_pattern
            {
                count += 1;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    count
}

pub(super) fn extract_first_string_arg<'a>(args: Node<'_>, src: &'a str) -> Option<&'a str> {
    let k = kinds();
    let mut cursor = args.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        let child = cursor.node();
        let cid = child.kind_id();
        if cid == k.string {
            return unquote_python_string(node_text_trimmed(child, src));
        }
        if cid == k.keyword_argument
            && let Some(kn) = child.child_by_field_name("name")
                && matches!(node_text_trimmed(kn, src), "path" | "rule")
                    && let Some(v) = child.child_by_field_name("value")
                        && v.kind_id() == k.string {
                            return unquote_python_string(node_text_trimmed(v, src));
                        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    None
}

pub(super) fn extract_kwarg_string<'a>(args: Node<'_>, src: &'a str, keys: &[&str]) -> Option<&'a str> {
    let k = kinds();
    let mut cursor = args.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.keyword_argument
            && let (Some(kn), Some(v)) = (
                child.child_by_field_name("name"),
                child.child_by_field_name("value"),
            ) {
                let k_text = node_text_trimmed(kn, src);
                if keys.contains(&k_text) && v.kind_id() == k.string {
                    return unquote_python_string(node_text_trimmed(v, src));
                }
            }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    None
}

pub(super) fn extract_methods_kwarg<'a>(args: Node<'_>, src: &'a str, out: &mut Vec<&'a str>) {
    let k = kinds();
    let mut cursor = args.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.keyword_argument
            && let Some(kn) = child.child_by_field_name("name")
                && node_text_trimmed(kn, src) == "methods"
                    && let Some(v) = child.child_by_field_name("value") {
                        let mut vcur = v.walk();
                        if vcur.goto_first_child() {
                            loop {
                                if vcur.node().kind_id() == k.string
                                    && let Some(m) =
                                        unquote_python_string(node_text_trimmed(vcur.node(), src))
                                    {
                                        out.push(normalize_http_method(m));
                                    }
                                if !vcur.goto_next_sibling() {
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

pub(super) fn is_python_fstring(node: Node<'_>, raw: &str) -> bool {
    let prefix_len = raw
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic())
        .count();
    if raw[..prefix_len]
        .bytes()
        .any(|b| b == b'f' || b == b'F')
    {
        return true;
    }
    let mut cur = node.walk();
    if cur.goto_first_child() {
        loop {
            if cur.node().kind() == "interpolation" {
                return true;
            }
            if !cur.goto_next_sibling() {
                break;
            }
        }
    }
    false
}

#[inline]
pub(super) fn has_python_string_prefix(raw: &str) -> bool {
    raw.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic())
}

pub(super) fn unquote_python_string(raw: &str) -> Option<&str> {
    let s = raw.trim_start_matches(['r', 'R', 'u', 'U', 'f', 'F', 'b', 'B']);
    for quote in ["\"\"\"", "'''", "\"", "'"] {
        if s.len() >= quote.len() * 2 && s.starts_with(quote) && s.ends_with(quote) {
            return Some(&s[quote.len()..s.len() - quote.len()]);
        }
    }
    None
}

pub(super) fn normalize_http_method(m: &str) -> &'static str {
    if m.eq_ignore_ascii_case("GET") {
        "GET"
    } else if m.eq_ignore_ascii_case("POST") {
        "POST"
    } else if m.eq_ignore_ascii_case("PUT") {
        "PUT"
    } else if m.eq_ignore_ascii_case("DELETE") {
        "DELETE"
    } else if m.eq_ignore_ascii_case("PATCH") {
        "PATCH"
    } else if m.eq_ignore_ascii_case("OPTIONS") {
        "OPTIONS"
    } else if m.eq_ignore_ascii_case("HEAD") {
        "HEAD"
    } else {
        "ANY"
    }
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

