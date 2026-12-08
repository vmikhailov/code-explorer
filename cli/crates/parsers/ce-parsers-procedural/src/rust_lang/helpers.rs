use super::*;

pub(super) fn has_cfg_test_attr(attrs: &[Node<'_>], src: &str) -> bool {
    attrs.iter().any(|a| {
        let t = node_text_trimmed(*a, src);
        t.contains("cfg(test)") || t.contains("cfg( test )")
    })
}

pub(super) fn has_rust_test_attr(attrs: &[Node<'_>], src: &str) -> bool {
    attrs.iter().any(|a| {
        let t = node_text_trimmed(*a, src);
        let inner = t.trim_start_matches("#[").trim_end_matches(']').trim();
        let name = inner.split('(').next().unwrap_or(inner).trim();
        let short = name.rsplit("::").next().unwrap_or(name).trim();
        matches!(short, "test" | "rstest" | "test_case" | "bench")
    })
}

pub(super) fn detect_impl_special_kind(
    attrs: &[Node<'_>],
    trait_raw: Option<&str>,
    imports: &[String],
    src: &str,
) -> ImplSpecialKind {
    let has_tonic_import = imports.iter().any(|i| i.starts_with("tonic"));
    for attr in attrs {
        let txt = node_text_trimmed(*attr, src);
        if (txt.contains("tonic::async_trait")
            || (txt.contains("async_trait") && (has_tonic_import || trait_raw.is_some())))
            && trait_raw.is_some()
                && (txt.contains("tonic") || has_tonic_import)
            {
                return ImplSpecialKind::TonicGrpc;
            }
        if contains_ident_token(txt, "Subscription")
            || contains_ident_token(txt, "graphql_subscription")
        {
            return ImplSpecialKind::GraphQlSubscription;
        }
        if contains_ident_token(txt, "Object") || contains_ident_token(txt, "graphql_object") {
            return ImplSpecialKind::GraphQlQuery;
        }
    }
    ImplSpecialKind::None
}

/// Extracts chained Axum method routers like `get(list_users).post(create_user)` or
/// Actix fluent routers like `web::get().to(list_users)`.
pub(super) fn extract_axum_or_actix_method_routers(
    node: Node<'_>,
    src: &str,
    out: &mut Vec<(String, String)>,
) {
    let mut cur = node;
    let mut collected: Vec<(String, String)> = Vec::new();
    let mut depth = 0usize;

    let k = kinds();
    while cur.kind_id() == k.call_expression && depth < 16 {
        depth += 1;
        let Some(func) = cur.child_by_field_name("function") else {
            break;
        };
        let (recv, method, _) = extract_rust_callee(func, src);
        let short = method.to_ascii_lowercase();

        if short == "to" && recv.to_ascii_lowercase().contains("web::") {
            let http_method = infer_actix_web_method(&recv.to_ascii_lowercase());
            let hname = first_arg_text(cur, src)
                .map(clean_rust_handler_name)
                .unwrap_or("");
            collected.push((http_method.to_owned(), hname.to_owned()));
            break;
        }

        if matches!(
            short.as_str(),
            "get" | "post" | "put" | "delete" | "patch" | "head" | "options" | "trace" | "any"
        ) {
            let upper = if short == "any" {
                "GET".to_owned()
            } else {
                short.to_ascii_uppercase()
            };
            let hname = first_arg_text(cur, src)
                .map(clean_rust_handler_name)
                .unwrap_or("");
            collected.push((upper, hname.to_owned()));
        }

        // Walk down receiver chain if `func` is a `field_expression`
        if func.kind_id() == k.field_expression
            && let Some(val) = func.child_by_field_name("value") {
                cur = val;
                continue;
            }
        break;
    }

    collected.reverse();
    out.extend(collected);
}

pub(super) fn is_arg_of_route_call(node: Node<'_>, src: &str) -> bool {
    let k = kinds();
    let Some(args) = node.parent() else {
        return false;
    };
    if args.kind_id() != k.arguments {
        return false;
    }
    let Some(parent_call) = args.parent() else {
        return false;
    };
    if parent_call.kind_id() != k.call_expression {
        return false;
    }
    let Some(func) = parent_call.child_by_field_name("function") else {
        return false;
    };
    let (_, m, _) = extract_rust_callee(func, src);
    matches!(m, "route" | "route_service" | "at")
}

pub(super) fn first_arg_node(call: Node<'_>) -> Option<Node<'_>> {
    let args = call.child_by_field_name("arguments")?;
    let mut cursor = args.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            if child.is_named() {
                return Some(child);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

pub(super) fn first_arg_text<'a>(call: Node<'_>, src: &'a str) -> Option<&'a str> {
    first_arg_node(call).map(|n| node_text_trimmed(n, src))
}

pub(super) fn clean_rust_handler_name(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed.rsplit("::").next().unwrap_or(trimmed).trim()
}

pub(super) fn infer_actix_web_method(recv_lower: &str) -> &'static str {
    if recv_lower.contains("post") {
        "POST"
    } else if recv_lower.contains("put") {
        "PUT"
    } else if recv_lower.contains("delete") {
        "DELETE"
    } else if recv_lower.contains("patch") {
        "PATCH"
    } else if recv_lower.contains("head") {
        "HEAD"
    } else {
        "GET"
    }
}

pub(super) fn extract_diesel_table_macro_name(tt: Node<'_>, src: &str) -> Option<String> {
    let raw = node_text_trimmed(tt, src);
    let inner = raw
        .trim_start_matches('{')
        .trim_end_matches('}')
        .trim();
    // Skip optional `use ...;` lines inside `diesel::table!`
    for line in inner.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("use ")
            || trimmed.starts_with('#')
        {
            continue;
        }
        // Handle `schema.users (id)` or `users (id)`
        let head = trimmed.split(['(', '{', ' ']).next().unwrap_or("").trim();
        let tname = head.rsplit('.').next().unwrap_or(head).trim();
        if !tname.is_empty()
            && tname
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Some(tname.to_owned());
        }
    }
    None
}

pub(super) fn extract_named_attr_value(text: &str, key: &str) -> Option<String> {
    let idx = text.find(key)?;
    let after_key = text[idx + key.len()..].trim_start();
    let after_eq = after_key.strip_prefix('=')?.trim_start();
    if let Some(rest) = after_eq.strip_prefix('"') {
        let end = rest.find('"')?;
        let val = &rest[..end];
        if !val.is_empty() {
            return Some(val.to_owned());
        }
    } else {
        let val: String = after_eq
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == ':')
            .collect();
        let short = val.rsplit("::").next().unwrap_or(&val);
        if !short.is_empty() {
            return Some(short.to_owned());
        }
    }
    None
}

pub(super) fn contains_ident_token(text: &str, target: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|tok| tok == target)
}

pub(super) fn rust_visibility<'a>(node: Node<'_>, src: &'a str) -> &'a str {
    if let Some(vis) = first_child_of_kind_id(node, kinds().visibility_modifier) {
        let txt = node_text_trimmed(vis, src);
        if !txt.is_empty() {
            return txt;
        }
    }
    "private"
}

pub(super) fn extract_rust_attr_names(attrs: &[Node<'_>], src: &str) -> Option<String> {
    if attrs.is_empty() {
        return None;
    }
    let mut names: Vec<&str> = Vec::new();
    for attr in attrs {
        let t = node_text_trimmed(*attr, src);
        let inner = t
            .trim_start_matches("#!")
            .trim_start_matches('#')
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .trim();
        let head = inner.split(['(', '{', '=']).next().unwrap_or(inner).trim();
        if !head.is_empty() && !names.contains(&head) {
            names.push(head);
        }
    }
    if names.is_empty() {
        None
    } else {
        Some(names.join(", "))
    }
}

pub(super) fn join_rust_path(prefix: Option<&str>, name: &str) -> String {
    match prefix {
        Some(p) if !p.is_empty() => {
            let mut s = String::with_capacity(p.len() + 2 + name.len());
            s.push_str(p);
            s.push_str("::");
            s.push_str(name);
            s
        }
        _ => name.to_owned(),
    }
}

#[inline]
pub(super) fn split_rust_path(raw: &str) -> (Option<&str>, &str) {
    match raw.rsplit_once("::") {
        Some((q, name)) if !name.is_empty() => (Some(q), name),
        _ => (None, raw),
    }
}

pub(super) fn strip_rust_generics(raw: &str) -> &str {
    let s = raw.trim().trim_start_matches('&').trim();
    match s.find('<') {
        Some(idx) => s[..idx].trim(),
        None => s,
    }
}

pub(super) fn collect_use_paths(node: Node<'_>, src: &str, prefix: &str, out: &mut Vec<String>) {
    let k = kinds();
    let nid = node.kind_id();
    if nid == k.scoped_identifier
        || nid == k.identifier
        || nid == k.crate_kw
        || nid == k.super_kw
        || nid == k.self_kw
    {
        let txt = node_text_trimmed(node, src);
        if !txt.is_empty() {
            if prefix.is_empty() {
                out.push(txt.to_owned());
            } else {
                let mut full = String::with_capacity(prefix.len() + 2 + txt.len());
                full.push_str(prefix);
                full.push_str("::");
                full.push_str(txt);
                out.push(full);
            }
        }
    } else if nid == k.use_as_clause {
        if let Some(path) = node.child_by_field_name("path") {
            collect_use_paths(path, src, prefix, out);
        }
    } else if nid == k.use_wildcard {
        let txt = node_text_trimmed(node, src);
        if prefix.is_empty() {
            out.push(txt.to_owned());
        } else {
            let mut full = String::with_capacity(prefix.len() + 2 + txt.len());
            full.push_str(prefix);
            full.push_str("::");
            full.push_str(txt);
            out.push(full);
        }
    } else if nid == k.scoped_use_list {
        let path_part = node
            .child_by_field_name("path")
            .map(|n| node_text_trimmed(n, src))
            .unwrap_or("");
        let next_prefix = if prefix.is_empty() {
            path_part.to_owned()
        } else if path_part.is_empty() {
            prefix.to_owned()
        } else {
            let mut full = String::with_capacity(prefix.len() + 2 + path_part.len());
            full.push_str(prefix);
            full.push_str("::");
            full.push_str(path_part);
            full
        };
        if let Some(list) = node.child_by_field_name("list") {
            collect_use_paths(list, src, &next_prefix, out);
        }
    } else if nid == k.use_list {
        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let child = cursor.node();
                if child.is_named() {
                    collect_use_paths(child, src, prefix, out);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
}

pub(super) fn count_rust_params(params: Node<'_>) -> u32 {
    let k = kinds();
    let mut count = 0u32;
    let mut cursor = params.walk();
    if cursor.goto_first_child() {
        loop {
            let cid = cursor.node().kind_id();
            if cid == k.parameter || cid == k.self_parameter {
                count += 1;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    count
}

pub(super) fn extract_quoted_str(raw: &str) -> Option<&str> {
    let start = raw.find('"')?;
    let rest = &raw[start + 1..];
    let end = rest.find('"')?;
    Some(&rest[..end])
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

