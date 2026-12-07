use super::*;

pub(super) fn collect_top_level_imports(
    root: Node<'_>,
    src: &str,
    file_id: &str,
    imports: &mut Vec<String>,
    pf: &mut ParsedFile,
) {
    let k = kinds();
    let mut cursor = root.walk();
    for child in root.children(&mut cursor) {
        if child.kind_id() == k.import {
            let text = node_text_trimmed(child, src);
            let target = text
                .strip_prefix("import")
                .map(str::trim)
                .unwrap_or(text)
                .split_whitespace()
                .next()
                .unwrap_or("");
            if !target.is_empty() {
                let (line, _) = line_range(child);
                imports.push(target.to_owned());
                pf.add_unresolved(
                    UnresolvedRef::new(file_id, target, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }
        }
    }
}

pub(super) fn detect_database_configuration(src: &str, file_path: &str, file_id: &str, pf: &mut ParsedFile) {
    let lower = src.to_ascii_lowercase();
    let engines: &[(&[&str], &str, &str)] = &[
        (
            &["org.postgresql.driver", "jdbc:postgresql:"],
            "PostgreSQL",
            "postgresql",
        ),
        (&["org.h2.driver", "jdbc:h2:"], "H2", "h2"),
        (
            &[
                "com.mysql.cj.jdbc.driver",
                "com.mysql.jdbc.driver",
                "jdbc:mysql:",
            ],
            "MySQL",
            "mysql",
        ),
    ];

    for (markers, engine, slug) in engines {
        if markers.iter().any(|m| lower.contains(m)) {
            let db_id = ids::database_id(engine, slug);
            pf.add_node(
                ExtractedNode::new(&db_id, NodeKind::Database, *engine)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_prop("engine", json!(engine)),
            );
            pf.add_edge(ExtractedEdge::new(file_id, &db_id, RelationshipKind::UsesDb));
        }
    }

    if (lower.contains("roomdatabase")
        || lower.contains("databasebuilder")
        || lower.contains("androidx.room"))
        && let Some(cap) = ROOM_DB_BUILDER_RE.captures(src) {
            let db_name = cap[1].trim();
            if !db_name.is_empty() {
                let db_id = ids::database_id("SQLite", db_name);
                pf.add_node(
                    ExtractedNode::new(&db_id, NodeKind::Database, format!("SQLite.{db_name}"))
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_prop("engine", json!("SQLite"))
                        .with_prop("provider", json!("Room")),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &db_id, RelationshipKind::UsesDb));
            }
        }
}

pub(super) fn extract_supplemental_kotlin_patterns(
    src: &str,
    file_path: &str,
    project_key: &str,
    file_id: &str,
    imports: &[String],
    is_test: bool,
    pf: &mut ParsedFile,
) {
    if is_test {
        return;
    }

    // http4k infix route binding: `"/users/{id}" bind Method.GET`
    if imports.iter().any(|i| i.starts_with("org.http4k")) {
        for cap in HTTP4K_BIND_RE.captures_iter(src) {
            let path = normalize_http_route("", &cap[1]);
            let verb = cap[2].to_ascii_uppercase();
            let ep_id = ids::endpoint_id(project_key, &verb, &path);
            pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{verb} {path}"))
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_prop("http_method", json!(verb))
                    .with_prop("route", json!(path))
                    .with_prop("framework", json!("http4k")),
            );
            pf.add_edge(ExtractedEdge::new(
                file_id,
                &ep_id,
                RelationshipKind::Exposes,
            ));
        }
    }

    // AWS SDK Kotlin client references
    if imports.iter().any(|i| i.starts_with("aws.sdk.kotlin")) {
        let mut seen = FxHashSet::default();
        for cap in AWS_CLIENT_RE.captures_iter(src) {
            let Some(svc) = cap.get(1).map(|m| m.as_str()) else {
                continue;
            };
            if seen.insert(svc) {
                emit_external_service_call(
                    pf,
                    file_path,
                    file_id,
                    &format!("aws:{svc}"),
                    "SDK",
                    svc,
                    1,
                );
            }
        }
    }
}

// =============================================================================
// Tree-sitter Kotlin AST helpers
// =============================================================================

pub(super) fn extract_package_name<'a>(pkg_header: Node<'_>, src: &'a str) -> &'a str {
    let k = kinds();
    let mut cursor = pkg_header.walk();
    for child in pkg_header.children(&mut cursor) {
        let cid = child.kind_id();
        if cid == k.qualified_identifier || cid == k.identifier {
            let txt = node_text_trimmed(child, src);
            if !txt.is_empty() {
                return txt;
            }
        }
    }
    ""
}

pub(super) fn extract_kotlin_ident<'a>(node: Node<'_>, src: &'a str) -> &'a str {
    if let Some(name_node) = node.child_by_field_name("name") {
        let txt = node_text_trimmed(name_node, src);
        if !txt.is_empty() {
            return txt;
        }
    }
    let k = kinds();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind_id() == k.identifier {
            let txt = node_text_trimmed(child, src);
            if !txt.is_empty() {
                return txt;
            }
        }
    }
    ""
}

pub(super) fn kotlin_type_detail(node: Node<'_>, src: &str) -> &'static str {
    let k = kinds();
    let nid = node.kind_id();
    if nid == k.companion_object {
        return "companion_object";
    }
    if nid == k.object_declaration {
        return "object";
    }
    let text = node_text_trimmed(node, src);
    let header = text.split('{').next().unwrap_or(text);
    if header.contains("interface ") {
        "interface"
    } else if header.contains("enum class") {
        "enum"
    } else if header.contains("data class") {
        "data_class"
    } else if header.contains("sealed class") || header.contains("sealed interface") {
        "sealed_class"
    } else if header.contains("annotation class") {
        "annotation_class"
    } else {
        "class"
    }
}

pub(super) struct SupertypeInfo {
    pub(super) clean_name: String,
    pub(super) raw_text: String,
}

pub(super) fn extract_kotlin_supertypes<'a>(
    node: Node<'_>,
    type_id: &str,
    type_name: &'a str,
    src: &'a str,
    is_test: bool,
    pf: &mut ParsedFile,
    base_types_out: &mut Vec<BaseTypeSite<'a>>,
) -> Vec<SupertypeInfo> {
    let k = kinds();
    let mut out = Vec::new();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let cid = child.kind_id();
        if cid == k.delegation_specifiers {
            let mut sc = child.walk();
            for spec in child.children(&mut sc) {
                if spec.kind_id() == k.delegation_specifier {
                    record_supertype(
                        spec,
                        type_id,
                        type_name,
                        src,
                        is_test,
                        pf,
                        &mut out,
                        base_types_out,
                    );
                }
            }
        } else if cid == k.delegation_specifier {
            record_supertype(
                child,
                type_id,
                type_name,
                src,
                is_test,
                pf,
                &mut out,
                base_types_out,
            );
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(super) fn record_supertype<'a>(
    spec: Node<'_>,
    type_id: &str,
    type_name: &'a str,
    src: &'a str,
    is_test: bool,
    pf: &mut ParsedFile,
    out: &mut Vec<SupertypeInfo>,
    base_types_out: &mut Vec<BaseTypeSite<'a>>,
) {
    let raw = node_text_trimmed(spec, src);
    let cleaned = raw
        .split('(')
        .next()
        .unwrap_or("")
        .split('<')
        .next()
        .unwrap_or("")
        .trim();
    if cleaned.is_empty() {
        return;
    }
    let simple = cleaned.rsplit('.').next().unwrap_or(cleaned).trim();
    let (line, _) = line_range(spec);
    pf.add_unresolved(
        UnresolvedRef::new(type_id, cleaned, RelationshipKind::InheritsFrom).with_line(line),
    );
    base_types_out.push(BaseTypeSite {
        type_id: type_id.to_owned(),
        type_name,
        base_raw: raw,
        base_simple: simple,
        line,
        is_test,
    });
    out.push(SupertypeInfo {
        clean_name: cleaned.to_owned(),
        raw_text: raw.to_owned(),
    });
}

pub(super) fn collect_kotlin_decorator_sites<'a>(
    node: Node<'_>,
    src: &'a str,
    owner_id: &str,
    target_id: &str,
    target_name: &str,
    is_type_level: bool,
    out: &mut Vec<DecoratorSite<'a>>,
) {
    let k = kinds();
    let Some(mods) = first_child_of_kind_id(node, k.modifiers) else {
        return;
    };
    let mut cursor = mods.walk();
    for child in mods.children(&mut cursor) {
        if child.kind_id() == k.annotation {
            let raw = node_text_trimmed(child, src);
            let body = raw.strip_prefix('@').unwrap_or(raw).trim();
            let without_site = match body.find(':') {
                Some(idx) if !body[..idx].contains('(') => body[idx + 1..].trim(),
                _ => body,
            };
            let (full_name, args_text) = match without_site.find('(') {
                Some(open) => {
                    let close = without_site.rfind(')').unwrap_or(without_site.len());
                    let args = if close > open {
                        &without_site[open + 1..close]
                    } else {
                        ""
                    };
                    (without_site[..open].trim(), args.trim())
                }
                None => (without_site.trim(), ""),
            };
            let short_name = full_name.rsplit('.').next().unwrap_or(full_name).trim();
            if short_name.is_empty() {
                continue;
            }
            let (line, _) = start_position_1based(child);
            let mut args = Vec::new();
            if !args_text.is_empty() {
                for part in split_top_level_commas(args_text) {
                    let p = part.trim();
                    if p.is_empty() {
                        continue;
                    }
                    args.push(CallArg {
                        raw: p,
                        string_value: extract_first_string_literal(p),
                        is_numeric: false,
                    });
                }
            }
            out.push(DecoratorSite {
                name: short_name,
                args,
                line,
                owner_id: owner_id.to_owned(),
                target_id: target_id.to_owned(),
                target_name: target_name.to_owned(),
                class_route_prefix: String::new(),
                is_type_level,
            });
        }
    }
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut depth = 0i32;
    let mut in_str = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && in_str {
            i += 2;
            continue;
        }
        if b == b'"' {
            in_str = !in_str;
        } else if !in_str {
            match b {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b',' if depth == 0 => {
                    out.push(&s[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

pub(super) fn extract_annotations(node: Node<'_>, src: &str) -> Vec<AnnotationInfo> {
    let k = kinds();
    let mut anns = Vec::new();
    let Some(mods) = first_child_of_kind_id(node, k.modifiers) else {
        return anns;
    };
    let mut cursor = mods.walk();
    for child in mods.children(&mut cursor) {
        if child.kind_id() == k.annotation
            && let Some(info) = parse_annotation_node(child, src) {
                anns.push(info);
            }
    }
    anns
}

pub(super) fn parse_annotation_node(ann: Node<'_>, src: &str) -> Option<AnnotationInfo> {
    let raw = node_text_trimmed(ann, src);
    let body = raw.strip_prefix('@').unwrap_or(raw).trim();
    // Strip optional use-site target (e.g. `get:`, `field:`)
    let without_site = match body.find(':') {
        Some(idx) if !body[..idx].contains('(') => body[idx + 1..].trim(),
        _ => body,
    };
    let (full_name, args_text) = match without_site.find('(') {
        Some(open) => {
            let close = without_site.rfind(')').unwrap_or(without_site.len());
            let args = if close > open {
                &without_site[open + 1..close]
            } else {
                ""
            };
            (without_site[..open].trim(), args.trim())
        }
        None => (without_site.trim(), ""),
    };
    let short_name = full_name.rsplit('.').next().unwrap_or(full_name).trim();
    if short_name.is_empty() {
        return None;
    }
    let string_args = extract_all_string_literals(args_text);
    Some(AnnotationInfo {
        name: short_name.to_owned(),
        args_text: args_text.to_owned(),
        string_args,
    })
}

pub(super) fn extract_param_type(param_node: Node<'_>, src: &str) -> Option<String> {
    let k = kinds();
    let mut cursor = param_node.walk();
    for child in param_node.children(&mut cursor) {
        let cid = child.kind_id();
        if cid == k.user_type
            || cid == k.nullable_type
            || cid == k.function_type
            || cid == k.parenthesized_type
            || cid == k.type_
        {
            let txt = node_text_trimmed(child, src);
            if !txt.is_empty() {
                return Some(txt.to_owned());
            }
        }
    }
    None
}

pub(super) fn find_direct_string_initializer(prop_node: Node<'_>, src: &str) -> Option<String> {
    let k = kinds();
    let mut cursor = prop_node.walk();
    for child in prop_node.children(&mut cursor) {
        let cid = child.kind_id();
        if cid == k.string_literal || cid == k.multiline_string_literal {
            return unquote_kotlin_string(node_text_trimmed(child, src));
        }
    }
    None
}

pub(super) fn extract_call_parts<'a>(call_node: Node<'_>, src: &'a str) -> Option<(&'a str, &'a str, &'a str)> {
    let k = kinds();
    let mut first = call_node.child(0)?;
    // Unwrap nested `call_expression(call_expression(fn, (args)), { lambda })`
    while first.kind_id() == k.call_expression {
        first = first.child(0)?;
    }
    let full = node_text_trimmed(first, src);
    if full.is_empty() {
        return None;
    }
    if first.kind_id() == k.navigation_expression
        && let Some(dot) = full.rfind('.') {
            let recv = full[..dot].trim().trim_end_matches('?');
            let meth = full[dot + 1..]
                .split('<')
                .next()
                .unwrap_or("")
                .trim();
            if !meth.is_empty() {
                return Some((recv, meth, full));
            }
        }
    let meth = full
        .rsplit('.')
        .next()
        .unwrap_or(full)
        .split('<')
        .next()
        .unwrap_or("")
        .trim();
    if meth.is_empty() {
        return None;
    }
    let recv = full
        .rfind('.')
        .map(|i| full[..i].trim().trim_end_matches('?'))
        .unwrap_or("");
    Some((recv, meth, full))
}

pub(super) fn extract_call_args<'a>(call_node: Node<'_>, src: &'a str) -> Vec<CallArg<'a>> {
    let k = kinds();
    let mut args = Vec::new();
    let val_args = first_child_of_kind_id(call_node, k.value_arguments).or_else(|| {
        let first = call_node.child(0)?;
        if first.kind_id() == k.call_expression {
            first_child_of_kind_id(first, k.value_arguments)
        } else {
            None
        }
    });
    let Some(val_args) = val_args else {
        return args;
    };
    let mut cursor = val_args.walk();
    for child in val_args.children(&mut cursor) {
        if child.kind_id() == k.value_argument {
            if args.len() >= MAX_CALL_SITE_ARGS {
                break;
            }
            let raw = node_text_trimmed(child, src);
            // Unwrap named argument `name = expr` to inspect the value expression
            let expr_node = find_value_arg_expr(child).unwrap_or(child);
            let expr_text = node_text_trimmed(expr_node, src);
            let expr_kid = expr_node.kind_id();
            let string_value = if expr_kid == k.string_literal || expr_kid == k.multiline_string_literal {
                unquote_kotlin_string(expr_text)
            } else {
                None
            };
            let is_numeric = expr_kid == k.number_literal || expr_kid == k.float_literal;
            args.push(CallArg {
                raw,
                string_value,
                is_numeric,
            });
        }
    }
    args
}

pub(super) fn find_value_arg_expr(val_arg: Node<'_>) -> Option<Node<'_>> {
    let mut cursor = val_arg.walk();
    let mut last_named = None;
    for child in val_arg.children(&mut cursor) {
        if child.is_named() {
            last_named = Some(child);
        }
    }
    last_named
}

pub(super) fn extract_di_target_type<'a>(call_node: Node<'_>, args: &[CallArg<'a>], src: &'a str) -> Option<&'a str> {
    let k = kinds();
    // 1. `singleOf(::UserService)`
    if let Some(first) = args.first()
        && let Some(rest) = first.raw.strip_prefix("::") {
            let clean = rest.trim();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    // 2. Explicit type argument `single<UserRepo> { ... }`
    if let Some(ta) = first_child_of_kind_id(call_node, k.type_arguments) {
        let txt = node_text_trimmed(ta, src)
            .trim_start_matches('<')
            .trim_end_matches('>')
            .split(',')
            .next()
            .unwrap_or("")
            .trim();
        if !txt.is_empty() {
            return Some(txt);
        }
    }
    // 3. Constructor call inside trailing lambda `{ UserService(get()) }`
    if let Some(lam) = first_child_of_kind_id(call_node, k.annotated_lambda)
        .or_else(|| first_child_of_kind_id(call_node, k.lambda_literal))
    {
        let txt = node_text_trimmed(lam, src);
        for tok in txt.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
            if tok.as_bytes().first().is_some_and(|b| b.is_ascii_uppercase()) {
                return Some(tok);
            }
        }
    }
    None
}

// =============================================================================
// String, annotation & SQL utility helpers
// =============================================================================

pub(super) fn unquote_kotlin_string(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.len() >= 6 && t.starts_with("\"\"\"") && t.ends_with("\"\"\"") {
        return Some(t[3..t.len() - 3].trim().to_owned());
    }
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        return Some(t[1..t.len() - 1].to_owned());
    }
    if t.len() >= 2 && t.starts_with('\'') && t.ends_with('\'') {
        return Some(t[1..t.len() - 1].to_owned());
    }
    None
}

pub(super) fn extract_first_string_literal(text: &str) -> Option<String> {
    extract_all_string_literals(text).into_iter().next()
}

pub(super) fn extract_all_string_literals(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if i + 2 < len && bytes[i] == b'"' && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
            i += 3;
            let start = i;
            while i + 2 < len
                && !(bytes[i] == b'"' && bytes[i + 1] == b'"' && bytes[i + 2] == b'"')
            {
                i += 1;
            }
            if i + 2 < len {
                out.push(text[start..i].trim().to_owned());
                i += 3;
                continue;
            }
            break;
        }
        if bytes[i] == b'"' {
            i += 1;
            let start = i;
            while i < len && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                i += 1;
            }
            if i < len {
                out.push(text[start..i].to_owned());
                i += 1;
                continue;
            }
            break;
        }
        i += 1;
    }
    out
}

pub(super) fn extract_repository_entity(raw_super: &str) -> Option<String> {
    const REPOS: &[&str] = &[
        "PanacheRepository<",
        "CrudRepository<",
        "PageableRepository<",
        "GenericRepository<",
        "JpaRepository<",
        "JdbcRepository<",
        "ReactiveCrudRepository<",
        "CoroutineCrudRepository<",
        "MongoRepository<",
    ];
    for kw in REPOS {
        if let Some(idx) = raw_super.find(kw) {
            let after = &raw_super[idx + kw.len()..];
            let end = after.find(['>', ',']).unwrap_or(after.len());
            let entity = after[..end].trim();
            if !entity.is_empty() {
                return Some(entity.to_owned());
            }
        }
    }
    None
}

pub(super) fn extract_kotlin_class_refs(args_text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in args_text.split("::class") {
        let candidate = part
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or("")
            .trim();
        if !candidate.is_empty()
            && candidate
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_uppercase())
            && args_text.contains(&format!("{candidate}::class"))
        {
            out.push(candidate.to_owned());
        }
    }
    out
}

pub(super) fn normalize_mybatis_params(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && (bytes[i] == b'#' || bytes[i] == b'$') && bytes[i + 1] == b'{'
            && let Some(close) = sql[i + 2..].find('}') {
                out.push_str("@p");
                i = i + 2 + close + 1;
                continue;
            }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

pub(super) fn clean_type_name(t: &str) -> &str {
    t.trim()
        .trim_end_matches('?')
        .split('<')
        .next()
        .unwrap_or("")
        .trim()
}

#[inline]
fn is_valid_kotlin_entity_ident(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2
        && bytes.len() <= 64
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'_')
}

pub(super) fn extract_inner_entity_type(param_type: &str) -> String {
    let t = param_type.trim().trim_end_matches('?');
    for wrapper in ["List<", "Set<", "Collection<", "Array<", "Iterable<"] {
        if let Some(rest) = t.strip_prefix(wrapper) {
            let inner = rest.trim_end_matches('>').trim().trim_end_matches('?');
            if is_valid_kotlin_entity_ident(inner) {
                return inner.to_owned();
            }
        }
    }
    let clean = clean_type_name(t);
    if is_valid_kotlin_entity_ident(clean) {
        clean.to_owned()
    } else {
        String::new()
    }
}

pub(super) fn qualify_name(pkg: Option<&str>, name: &str) -> String {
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

