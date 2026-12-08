use super::*;

pub(super) fn unwrap_ts_expr<'a>(mut node: Node<'a>, k: &TsKinds) -> Node<'a> {
    for _ in 0..4 {
        let nid = node.kind_id();
        if nid != 0
            && (nid == k.as_expression
                || nid == k.satisfies_expression
                || nid == k.non_null_expression
                || nid == k.type_assertion
                || nid == k.parenthesized_expression
                || nid == k.instantiation_expression)
            && let Some(inner) = node.named_child(0)
        {
            node = inner;
            continue;
        }
        break;
    }
    node
}

pub(super) fn unwrap_function_value<'a>(
    node: Node<'a>,
    src: &str,
    k: &TsKinds,
) -> Option<Node<'a>> {
    let nid = node.kind_id();
    if k.is_function_expr(nid) {
        return Some(node);
    }
    // Only unwrap genuine function-wrapper / HOC calls (e.g. `React.memo(...)`, `forwardRef(...)`),
    // NOT IIFEs (`(async () => {})()`) or array/collection transforms like `items.map(x => x.id)`.
    if nid == k.call_expression {
        let callee = node
            .child_by_field_name("function")
            .map(|f| {
                let t = node_text_trimmed(f, src);
                t.rsplit('.').next().unwrap_or(t)
            })
            .unwrap_or("");
        if !matches!(
            callee,
            "memo"
                | "forwardRef"
                | "observer"
                | "lazy"
                | "useCallback"
                | "debounce"
                | "throttle"
                | "defineComponent"
        ) {
            return None;
        }
        let args = node.child_by_field_name("arguments")?;
        let mut cursor = args.walk();
        if cursor.goto_first_child() {
            loop {
                let c = cursor.node();
                if k.is_function_expr(c.kind_id()) {
                    return Some(c);
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }
    None
}

pub(super) fn extract_ts_param_info<'a>(
    node: Node<'_>,
    source: &'a str,
    k: &TsKinds,
) -> Option<(&'a str, Option<&'a str>)> {
    let nid = node.kind_id();
    if nid == 0 {
        return None;
    }
    if nid == k.required_parameter || nid == k.optional_parameter {
        let pattern = node
            .child_by_field_name("pattern")
            .or_else(|| first_child_of_kind_id(node, k.identifier))
            .or_else(|| first_child_of_kind_id(node, k.rest_pattern))
            .or_else(|| first_child_of_kind_id(node, k.object_pattern))
            .or_else(|| first_child_of_kind_id(node, k.array_pattern))?;
        let name = extract_pattern_name(pattern, source, k);
        let data_type = extract_type_annotation_text(node, source, k);
        Some((name, data_type))
    } else if nid == k.rest_pattern || nid == k.rest_parameter {
        let name = first_child_of_kind_id(node, k.identifier)
            .map(|n| node_text_trimmed(n, source))
            .unwrap_or("...args");
        let data_type = extract_type_annotation_text(node, source, k);
        Some((name, data_type))
    } else if nid == k.identifier {
        Some((node_text_trimmed(node, source), None))
    } else if nid == k.assignment_pattern {
        let left = node.child_by_field_name("left")?;
        Some((extract_pattern_name(left, source, k), None))
    } else if nid == k.object_pattern || nid == k.array_pattern {
        Some((extract_pattern_name(node, source, k), None))
    } else {
        None
    }
}

pub(super) fn extract_pattern_name<'a>(
    pattern: Node<'_>,
    source: &'a str,
    k: &TsKinds,
) -> &'a str {
    let pid = pattern.kind_id();
    if pid == k.identifier {
        node_text_trimmed(pattern, source)
    } else if pid == k.rest_pattern {
        first_child_of_kind_id(pattern, k.identifier)
            .map(|n| node_text_trimmed(n, source))
            .unwrap_or("...rest")
    } else if pid == k.object_pattern {
        let txt = node_text_trimmed(pattern, source);
        if txt.len() <= 40 { txt } else { "{...}" }
    } else if pid == k.array_pattern {
        let txt = node_text_trimmed(pattern, source);
        if txt.len() <= 40 { txt } else { "[...]" }
    } else {
        node_text_trimmed(pattern, source)
    }
}

pub(super) fn extract_type_annotation_text<'a>(
    node: Node<'_>,
    source: &'a str,
    k: &TsKinds,
) -> Option<&'a str> {
    let ann = node
        .child_by_field_name("type")
        .or_else(|| first_child_of_kind_id(node, k.type_annotation))?;
    let txt = node_text_trimmed(ann, source)
        .trim_start_matches(':')
        .trim();
    if txt.is_empty() { None } else { Some(txt) }
}

pub(super) fn extract_call_args<'a>(
    call_node: Node<'_>,
    source: &'a str,
    max_args: usize,
    k: &TsKinds,
) -> Vec<CallArg<'a>> {
    let mut out = Vec::new();
    let Some(args) = call_node.child_by_field_name("arguments") else {
        return out;
    };
    let is_sql_sink_method = call_node
        .child_by_field_name("function")
        .map(|f| {
            let txt = node_text_trimmed(f, source);
            let m = txt.rsplit(['.', '?']).next().unwrap_or(txt);
            matches!(
                m,
                "query" | "createQueryJob" | "execute" | "executeQuery" | "raw"
            )
        })
        .unwrap_or(false);
    let mut cursor = args.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let raw = node_text_trimmed(c, source);
                let cid = c.kind_id();
                let (string_value, is_numeric) =
                    if cid == k.string || cid == k.template_string {
                        let s = strip_quotes(node_text(c, source));
                        (Some(s.to_owned()), false)
                    } else if cid == k.identifier && is_sql_sink_method {
                        (resolve_local_ts_string_ident(c, raw, source, k), false)
                    } else if cid == k.number
                        || (cid == k.unary_expression
                            && (raw.starts_with('-') || raw.starts_with('+'))
                            && raw[1..].bytes().next().is_some_and(|b| b.is_ascii_digit()))
                    {
                        (None, true)
                    } else {
                        (None, false)
                    };
                out.push(CallArg {
                    raw,
                    string_value,
                    is_numeric,
                });
                if out.len() >= max_args {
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

fn resolve_local_ts_string_ident(
    ident_node: Node<'_>,
    var_name: &str,
    source: &str,
    k: &TsKinds,
) -> Option<String> {
    if var_name.is_empty() {
        return None;
    }
    let mut curr_opt = ident_node.parent();
    let mut steps = 0usize;
    while let Some(curr) = curr_opt {
        steps += 1;
        if steps > 50 {
            break;
        }
        let cid = curr.kind_id();
        if cid == k.statement_block || cid == k.program {
            let mut cursor = curr.walk();
            if cursor.goto_first_child() {
                loop {
                    let child = cursor.node();
                    let target = if child.kind_id() == k.export_statement {
                        child
                            .child_by_field_name("declaration")
                            .unwrap_or(child)
                    } else {
                        child
                    };
                    let tid = target.kind_id();
                    if tid == k.lexical_declaration || tid == k.variable_declaration {
                        let mut dc = target.walk();
                        if dc.goto_first_child() {
                            loop {
                                let decl = dc.node();
                                if decl.kind_id() == k.variable_declarator
                                    && child_by_field_text(decl, "name", source) == Some(var_name)
                                    && let Some(val) = decl.child_by_field_name("value")
                                {
                                    let vid = val.kind_id();
                                    if vid == k.string || vid == k.template_string {
                                        return Some(strip_quotes(node_text(val, source)).to_owned());
                                    } else if vid == k.object {
                                        let mut oc = val.walk();
                                        if oc.goto_first_child() {
                                            loop {
                                                let p = oc.node();
                                                if p.kind_id() == k.pair
                                                    && child_by_field_text(p, "key", source)
                                                        .map(strip_quotes)
                                                        == Some("query")
                                                    && let Some(qv) = p.child_by_field_name("value")
                                                {
                                                    let qvid = qv.kind_id();
                                                    if qvid == k.string || qvid == k.template_string
                                                    {
                                                        return Some(
                                                            strip_quotes(node_text(qv, source))
                                                                .to_owned(),
                                                        );
                                                    } else if qvid == k.identifier {
                                                        return resolve_local_ts_string_ident(
                                                            qv,
                                                            node_text_trimmed(qv, source),
                                                            source,
                                                            k,
                                                        );
                                                    }
                                                }
                                                if !oc.goto_next_sibling() {
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                }
                                if !dc.goto_next_sibling() {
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
        }
        curr_opt = curr.parent();
    }
    None
}

pub(super) fn collect_direct_decorators<'a>(node: Node<'a>, k: &TsKinds) -> Vec<Node<'a>> {
    let mut decs = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.decorator) {
                decs.push(c);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    decs
}

pub(super) fn collect_preceding_sibling_decorators<'a>(
    node: Node<'a>,
    k: &TsKinds,
) -> Vec<Node<'a>> {
    let mut decs = Vec::new();
    let mut prev = node.prev_named_sibling();
    while let Some(sib) = prev {
        if is_kind(sib, k.decorator) {
            decs.push(sib);
            prev = sib.prev_named_sibling();
        } else {
            break;
        }
    }
    decs.reverse();
    decs
}

pub(super) fn find_controller_prefix(
    decorators: &[Node<'_>],
    source: &str,
    k: &TsKinds,
) -> Option<String> {
    for dec in decorators {
        if let Some(call) = first_child_of_kind_id(*dec, k.call_expression)
            && let Some(func) = call.child_by_field_name("function")
        {
            let fname = node_text_trimmed(func, source);
            let short = fname.rsplit('.').next().unwrap_or(fname);
            if matches!(short, "Controller" | "JsonController") {
                let route = first_ts_string_arg(call, source, k).unwrap_or("");
                return Some(route.to_owned());
            }
        }
    }
    None
}

pub(super) fn split_qualified_name(lhs: &str) -> (&str, &str) {
    if let Some((owner, short)) = lhs.rsplit_once('.') {
        (owner.trim(), short.trim())
    } else {
        ("", lhs.trim())
    }
}

pub(super) fn has_child_keyword(node: Node<'_>, keyword: &str, source: &str) -> bool {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if !c.is_named() && node_text_trimmed(c, source) == keyword {
                return true;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    false
}

pub(super) fn extract_ts_visibility(node: Node<'_>, source: &str, k: &TsKinds) -> &'static str {
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if is_kind(c, k.accessibility_modifier) {
                match node_text_trimmed(c, source) {
                    "public" => return "public",
                    "private" => return "private",
                    "protected" => return "protected",
                    _ => {}
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    "public"
}

pub(super) fn count_ts_parameters(node: Node<'_>, k: &TsKinds) -> u32 {
    if let Some(param) = node.child_by_field_name("parameter")
        && param.is_named()
    {
        return 1;
    }
    let Some(params) = node
        .child_by_field_name("parameters")
        .or_else(|| first_child_of_kind_id(node, k.formal_parameters))
    else {
        return 0;
    };
    let mut count = 0u32;
    let mut cursor = params.walk();
    if cursor.goto_first_child() {
        loop {
            let cid = cursor.node().kind_id();
            if cid != 0
                && (cid == k.required_parameter
                    || cid == k.optional_parameter
                    || cid == k.rest_parameter
                    || cid == k.identifier
                    || cid == k.assignment_pattern
                    || cid == k.rest_pattern
                    || cid == k.object_pattern
                    || cid == k.array_pattern)
            {
                count = count.saturating_add(1);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    count
}

pub(super) fn contains_jsx(node: Node<'_>, k: &TsKinds) -> bool {
    if k.jsx_element == 0 && k.jsx_self_closing_element == 0 {
        return false;
    }
    let mut found = false;
    walk_preorder(node, |n| {
        if !found {
            let nid = n.kind_id();
            if nid != 0 && (nid == k.jsx_element || nid == k.jsx_self_closing_element) {
                found = true;
            }
        }
    });
    found
}

#[inline]
#[allow(dead_code)]
pub(super) fn is_trivial_numeric_literal(val: &str) -> bool {
    matches!(val, "0" | "1" | "-1" | "+1" | "0.0" | "1.0")
}

/// Returns `true` when `callee` is a semantic sink call (SQL/DB, ORM, HTTP, Queue, Redis,
/// ExternalService) whose arguments are materialized as `CallArgument` nodes and used to scope
/// `Parameter` extraction (matching C# AST parity).
pub(super) fn is_semantic_sink_call(callee: &str) -> bool {
    let trimmed = callee.trim();
    if trimmed.is_empty() {
        return false;
    }

    let (recv, method) = match trimmed.rsplit_once('.') {
        Some((r, m)) => (Some(r.trim()), m.trim()),
        None => (None, trimmed),
    };

    if let Some(r) = recv {
        let root_recv = r.split('.').next().unwrap_or(r).trim();
        let last_recv = r.rsplit('.').next().unwrap_or(r).trim();
        if matches!(
            root_recv,
            "console"
                | "Math"
                | "Object"
                | "Array"
                | "JSON"
                | "Promise"
                | "Number"
                | "String"
                | "Boolean"
                | "Date"
                | "Symbol"
                | "Reflect"
                | "Intl"
                | "Buffer"
                | "RegExp"
                | "Error"
                | "TypeError"
                | "RangeError"
        ) || matches!(last_recv, "logger" | "log" | "console")
        {
            return false;
        }
        // HTTP verb methods require an HTTP-client-like receiver (excluding searchParams.get, form.get, Cookie.get, router.get, config.get, etc.)
        if matches!(method, "get" | "post" | "put" | "patch" | "delete" | "request") {
            let lower_recv = last_recv.to_ascii_lowercase();
            return lower_recv.contains("axios")
                || lower_recv.contains("http")
                || lower_recv.contains("client")
                || lower_recv.contains("fetch")
                || lower_recv == "got"
                || lower_recv == "ky"
                || lower_recv == "api"
                || lower_recv.ends_with("api")
                || lower_recv.contains("agent");
        }
    } else if matches!(method, "get" | "post" | "put" | "patch" | "delete" | "request") {
        return false;
    }

    matches!(
        method,
        "query"
            | "execute"
            | "executeQuery"
            | "raw"
            | "save"
            | "insert"
            | "fetch"
            | "publish"
            | "send"
            | "sendMessage"
            | "sendMessageToQueue"
            | "emit"
            | "subscribe"
            | "hget"
            | "hset"
            | "del"
            | "prepare"
            | "exec"
            | "createQueryBuilder"
            | "readFileSync"
            | "writeFileSync"
            | "readFile"
            | "writeFile"
    )
}

/// Collects all value-referenced identifiers inside an argument expression of a semantic sink call
/// (e.g. `id`, `dto.id` -> `dto`, `{ where: { id } }` -> `id`, `` `/${id}` `` -> `id`).
pub(super) fn collect_referenced_identifiers<'a>(
    arg_node: Node<'_>,
    source: &'a str,
    out: &mut FxHashSet<&'a str>,
    k: &TsKinds,
) {
    walk_preorder(arg_node, |n| {
        let nid = n.kind_id();
        if nid == k.identifier || nid == k.shorthand_property_identifier {
            let text = node_text_trimmed(n, source);
            if !text.is_empty()
                && !matches!(
                    text,
                    "this" | "undefined" | "null" | "true" | "false" | "NaN" | "Infinity"
                )
            {
                out.insert(text);
            }
        }
    });
}




/// Walks the Tree-sitter CST for `ERROR` / `MISSING` nodes (capped at 3 per file)
/// and emits `NodeKind::ScanIssue` nodes matching C# syntax error diagnostics.
pub(super) fn emit_syntax_error_issues(
    root: Node<'_>,
    ctx: &ParseContext<'_>,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    if !root.has_error() {
        return;
    }

    let rel_path = ids::normalize_path(ctx.file_path);
    let mut seen_positions: FxHashSet<(u32, u32)> = FxHashSet::default();
    let mut emitted = 0usize;

    #[allow(clippy::too_many_arguments)]
    fn visit(
        node: Node<'_>,
        source: &str,
        file_path: &str,
        rel_path: &str,
        file_id: &str,
        pf: &mut ParsedFile,
        seen_positions: &mut FxHashSet<(u32, u32)>,
        emitted: &mut usize,
    ) {
        if *emitted >= MAX_SYNTAX_ISSUES_PER_FILE || !node.has_error() {
            return;
        }

        if node.is_error() {
            let k = crate::typescript::kinds::kinds_for_node(node);
            let parent = node.parent();
            let parent_id = parent.map(|p| p.kind_id()).unwrap_or(0);
            let grandparent_id = parent.and_then(|p| p.parent()).map(|p| p.kind_id()).unwrap_or(0);
            if parent_id != 0
                && (parent_id == k.type_annotation
                    || parent_id == k.array
                    || parent_id == k.string
                    || parent_id == k.jsx_element
                    || parent_id == k.jsx_text
                    || parent_id == k.jsx_attribute
                    || parent_id == k.jsx_opening_element)
                || (grandparent_id != 0
                    && (grandparent_id == k.jsx_attribute || grandparent_id == k.jsx_element))
            {
                return;
            }
            if parent_id == k.parenthesized_expression
                && node_text_trimmed(node, source) == ","
            {
                return;
            }
            let (line, col) = start_position_1based(node);
            if seen_positions.insert((line, col)) {
                let parent_kind = if parent_id == k.statement_block {
                    "BlockStatement"
                } else if parent_id == 0 || parent_id == k.program {
                    "Program"
                } else {
                    parent.map(|p| p.kind()).unwrap_or("Program") // diagnostic-kind-display
                };
                let snippet = format_error_snippet(node, source);
                let issue_id = format!("ws:issue:{rel_path}:{line}:{col}");
                let message = format!("Syntax error in {parent_kind} near '{snippet}'");

                pf.add_node(
                    ExtractedNode::new(&issue_id, NodeKind::ScanIssue, "SyntaxError")
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_line_range(line, line)
                        .with_prop("category", "syntax_error")
                        .with_prop("severity", "warning")
                        .with_prop("line", line)
                        .with_prop("column", col)
                        .with_prop("message", message),
                );
                pf.add_edge(ExtractedEdge::new(
                    file_id,
                    &issue_id,
                    RelationshipKind::Contains,
                ));
                *emitted += 1;
            }
            return;
        }

        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                if *emitted >= MAX_SYNTAX_ISSUES_PER_FILE {
                    break;
                }
                let child = cursor.node();
                if child.has_error() {
                    visit(
                        child,
                        source,
                        file_path,
                        rel_path,
                        file_id,
                        pf,
                        seen_positions,
                        emitted,
                    );
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    visit(
        root,
        ctx.source,
        ctx.file_path,
        &rel_path,
        file_id,
        pf,
        &mut seen_positions,
        &mut emitted,
    );
}

pub(super) fn format_error_snippet(node: Node<'_>, source: &str) -> String {
    let raw = node_text_trimmed(node, source);
    let text = if raw.is_empty() {
        if node.is_missing() {
            node.kind() // diagnostic-kind-display
        } else {
            let start = node.start_byte().min(source.len());
            source
                .get(start..)
                .and_then(|s| s.lines().next())
                .map(str::trim)
                .unwrap_or("")
        }
    } else {
        raw
    };

    let mut out = String::new();
    let mut prev_ws = false;
    let mut count = 0usize;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_ws && !out.is_empty() {
                out.push(' ');
                prev_ws = true;
                count += 1;
            }
        } else {
            out.push(ch);
            prev_ws = false;
            count += 1;
        }
        if count >= 40 {
            break;
        }
    }
    out.trim_end().to_owned()
}

#[inline]
pub(super) fn is_pascal_case(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_uppercase())
}

#[inline]
pub(super) fn is_simple_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

#[inline]
pub(super) fn strip_quotes(s: &str) -> &str {
    s.trim().trim_matches(|c| matches!(c, '\'' | '"' | '`'))
}

#[inline]
pub(super) fn strip_generic_args(s: &str) -> &str {
    s.split('<').next().unwrap_or(s).trim()
}

#[inline]
pub(super) fn is_react_base_class(name: &str) -> bool {
    matches!(
        name,
        "Component" | "PureComponent" | "React.Component" | "React.PureComponent"
    )
}

pub(super) fn extract_heritage_targets<'a>(
    clause: Node<'_>,
    source: &'a str,
    k: &TsKinds,
) -> Vec<&'a str> {
    let mut targets = Vec::new();
    let mut cursor = clause.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            let cid = c.kind_id();
            if c.is_named() && cid != k.comment && cid != k.type_arguments {
                let text = node_text_trimmed(c, source);
                if !text.is_empty() {
                    targets.push(text);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    targets
}

pub(super) fn unwrap_ts_callee_expr<'a>(mut node: Node<'a>, k: &TsKinds) -> Node<'a> {
    for _ in 0..4 {
        node = unwrap_ts_expr(node, k);
        if node.kind_id() == k.await_expression
            && let Some(inner) = node.named_child(0)
        {
            node = inner;
            continue;
        }
        break;
    }
    node
}

pub(super) fn extract_ts_callee<'a>(
    fn_node: Node<'_>,
    source: &'a str,
    k: &TsKinds,
) -> (Option<&'a str>, &'a str) {
    let fn_node = unwrap_ts_callee_expr(fn_node, k);
    let fid = fn_node.kind_id();
    if fid == k.member_expression {
        let obj = fn_node
            .child_by_field_name("object")
            .map(|n| node_text_trimmed(n, source));
        let prop = fn_node
            .child_by_field_name("property")
            .map(|n| node_text_trimmed(n, source))
            .unwrap_or("");
        (obj, prop)
    } else if fid == k.identifier || fid == k.import || fid == k.super_kw {
        (None, node_text_trimmed(fn_node, source))
    } else {
        (None, "")
    }
}

#[inline]
pub(super) fn http_route_method(callee: &str) -> Option<&'static str> {
    match callee {
        "get" => Some("GET"),
        "post" => Some("POST"),
        "put" => Some("PUT"),
        "delete" | "del" => Some("DELETE"),
        "patch" => Some("PATCH"),
        "head" => Some("HEAD"),
        "options" => Some("OPTIONS"),
        "all" => Some("ANY"),
        _ => None,
    }
}

pub(super) fn is_router_receiver(recv: &str) -> bool {
    let last = recv.rsplit('.').next().unwrap_or(recv);
    last.eq_ignore_ascii_case("app")
        || last.eq_ignore_ascii_case("router")
        || last.eq_ignore_ascii_case("server")
        || last.eq_ignore_ascii_case("fastify")
        || last.eq_ignore_ascii_case("hono")
        || last.eq_ignore_ascii_case("api")
        || last.eq_ignore_ascii_case("routes")
}

pub(super) fn infer_js_web_framework(recv: &str) -> &'static str {
    let last = recv.rsplit('.').next().unwrap_or(recv);
    if last.eq_ignore_ascii_case("fastify") {
        "fastify"
    } else if last.eq_ignore_ascii_case("hono") {
        "hono"
    } else {
        "express"
    }
}

pub(super) fn first_ts_string_arg<'a>(
    call_node: Node<'_>,
    source: &'a str,
    k: &TsKinds,
) -> Option<&'a str> {
    let args = call_node.child_by_field_name("arguments")?;
    let mut cursor = args.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                let cid = c.kind_id();
                if cid == k.string || cid == k.template_string {
                    return Some(strip_quotes(node_text(c, source)));
                }
                return None;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    None
}

pub(super) fn extract_route_handlers<'a>(
    call_node: Node<'_>,
    source: &'a str,
    k: &TsKinds,
) -> Vec<&'a str> {
    let mut handlers = Vec::new();
    let Some(args) = call_node.child_by_field_name("arguments") else {
        return handlers;
    };
    let mut cursor = args.walk();
    let mut arg_index = 0usize;
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() {
                if arg_index > 0 {
                    let cid = c.kind_id();
                    if cid == k.identifier {
                        let name = node_text_trimmed(c, source);
                        if !matches!(name, "req" | "res" | "next" | "ctx" | "c") {
                            handlers.push(name);
                        }
                    } else if cid == k.member_expression {
                        handlers.push(node_text_trimmed(c, source));
                    }
                }
                arg_index += 1;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    handlers
}

pub(super) fn infer_ts_initializer_type<'a>(
    val_node: Node<'_>,
    source: &'a str,
    k: &TsKinds,
) -> Option<&'a str> {
    let mut curr = unwrap_ts_expr(val_node, k);
    for _ in 0..3 {
        if is_kind(curr, k.await_expression)
            && let Some(inner) = curr.named_child(0)
        {
            curr = unwrap_ts_expr(inner, k);
            continue;
        }
        break;
    }
    let cid = curr.kind_id();
    if cid == k.new_expression {
        if let Some(targ) = extract_first_type_arg_text(curr, source, k) {
            return Some(targ);
        }
        if let Some(ctor) = curr.child_by_field_name("constructor") {
            let txt = strip_generic_args(node_text_trimmed(ctor, source));
            if !txt.is_empty() {
                return Some(txt);
            }
        }
    } else if cid == k.call_expression {
        if let Some(func) = curr.child_by_field_name("function")
            && node_text_trimmed(func, source) == "inject"
            && let Some(args) = curr.child_by_field_name("arguments")
            && let Some(first) = args.named_child(0)
            && first.kind_id() == k.identifier
        {
            let txt = node_text_trimmed(first, source);
            if !txt.is_empty() {
                return Some(txt);
            }
        }
        if let Some(targ) = extract_first_type_arg_text(curr, source, k) {
            return Some(targ);
        }
    }
    None
}

fn extract_first_type_arg_text<'a>(
    node: Node<'_>,
    source: &'a str,
    k: &TsKinds,
) -> Option<&'a str> {
    let targs = node
        .child_by_field_name("type_arguments")
        .or_else(|| first_child_of_kind_id(node, k.type_arguments))?;
    let first = targs.named_child(0)?;
    let raw = node_text_trimmed(first, source);
    let unwrapped = if let Some(lt) = raw.find('<') {
        let outer = raw[..lt].trim();
        if matches!(outer, "Promise" | "Readonly" | "NonNullable" | "Awaited")
            && let Some(gt) = raw.rfind('>')
            && gt > lt + 1
        {
            raw[lt + 1..gt].split(',').next().unwrap_or("").trim()
        } else {
            outer
        }
    } else {
        raw
    };
    if unwrapped.is_empty() {
        None
    } else {
        Some(unwrapped)
    }
}

#[inline]
pub(super) fn is_ignored_callback_identifier(name: &str) -> bool {
    matches!(
        name,
        "true"
            | "false"
            | "null"
            | "undefined"
            | "this"
            | "arguments"
            | "window"
            | "document"
            | "global"
            | "globalThis"
            | "process"
            | "console"
            | "Math"
            | "JSON"
            | "Object"
            | "Array"
            | "String"
            | "Number"
            | "Boolean"
            | "Promise"
            | "Error"
            | "Symbol"
            | "Map"
            | "Set"
            | "Date"
            | "RegExp"
            | "req"
            | "res"
            | "next"
            | "err"
            | "error"
            | "ctx"
            | "event"
            | "e"
            | "item"
            | "x"
            | "y"
            | "acc"
            | "val"
    )
}

pub(super) fn extract_ts_const_string<'a>(
    val_opt: Option<Node<'_>>,
    source: &'a str,
    k: &TsKinds,
) -> Option<&'a str> {
    let val = unwrap_ts_expr(val_opt?, k);
    let vid = val.kind_id();
    if vid == k.string || vid == k.template_string {
        let s = strip_quotes(node_text_trimmed(val, source));
        if !s.is_empty() && s.len() <= 4096 {
            return Some(s);
        }
    } else if vid == k.binary_expression {
        let op_txt = val
            .child_by_field_name("operator")
            .map(|n| node_text_trimmed(n, source))
            .unwrap_or("");
        if op_txt == "??" || op_txt == "||" {
            return extract_ts_const_string(val.child_by_field_name("left"), source, k)
                .or_else(|| extract_ts_const_string(val.child_by_field_name("right"), source, k));
        }
    } else if vid == k.call_expression
        && let Some(func) = val.child_by_field_name("function")
        && node_text_trimmed(func, source) == "String"
        && let Some(args) = val.child_by_field_name("arguments")
    {
        return extract_ts_const_string(args.named_child(0), source, k);
    }
    None
}

/// Extracts string literals, template literals, `+` / `||` / `??` expressions,
/// identifier/member references (`API_BASE_URL`, `process.env.X`), `String(expr)`,
/// and `configService.get*('ENV_KEY')` calls for Layer 5 `ConstantRegistry` folding.
pub(super) fn extract_ts_foldable_expr(
    val_opt: Option<Node<'_>>,
    source: &str,
    k: &TsKinds,
) -> Option<String> {
    let val = unwrap_ts_expr(val_opt?, k);
    let vid = val.kind_id();
    if vid == k.binary_expression {
        if let Some(s) = extract_ts_const_string(val.child_by_field_name("left"), source, k) {
            let op_txt = val
                .child_by_field_name("operator")
                .map(|n| node_text_trimmed(n, source))
                .unwrap_or("");
            if op_txt == "??" || op_txt == "||" {
                return Some(s.to_owned());
            }
        }
        let txt = node_text_trimmed(val, source);
        if !txt.is_empty()
            && txt.len() <= 2048
            && (txt.contains('+') || txt.contains("||") || txt.contains("??"))
        {
            return Some(txt.to_owned());
        }
        return None;
    }
    if let Some(s) = extract_ts_const_string(Some(val), source, k) {
        return Some(s.to_owned());
    }
    if vid == k.call_expression {
        let callee = val
            .child_by_field_name("function")
            .map(|f| node_text_trimmed(f, source))
            .unwrap_or("");
        if callee == "String"
            && let Some(args) = val.child_by_field_name("arguments")
        {
            return extract_ts_foldable_expr(args.named_child(0), source, k);
        }
        let callee_low = callee.to_ascii_lowercase();
        let method_low = callee_low.rsplit('.').next().unwrap_or(callee_low.as_str());
        if (callee_low.contains("config") || callee_low.contains("env"))
            && method_low.starts_with("get")
            && let Some(env_key) = first_ts_string_arg(val, source, k)
            && !env_key.is_empty()
        {
            return Some(format!("process.env.{env_key}"));
        }
        if (callee_low.contains("link_generator")
            || callee_low.contains("linkgenerator")
            || method_low == "gethost"
            || method_low == "geturl")
            && let Some(arg_val) = first_ts_string_arg(val, source, k)
            && !arg_val.is_empty()
        {
            return Some(arg_val.to_owned());
        }
        return None;
    }
    if vid == k.binary_expression {
        let txt = node_text_trimmed(val, source);
        if !txt.is_empty() && txt.len() <= 2048 && (txt.contains('+') || txt.contains("||") || txt.contains("??")) {
            return Some(txt.to_owned());
        }
        return None;
    }
    if vid == k.identifier || vid == k.member_expression {
        let txt = node_text_trimmed(val, source);
        if !txt.is_empty()
            && txt.len() <= 256
            && !matches!(txt, "true" | "false" | "null" | "undefined" | "this")
        {
            return Some(txt.to_owned());
        }
    }
    None
}

pub(super) fn extract_host_builder_url(
    var_name: &str,
    val_opt: Option<Node<'_>>,
    source: &str,
    k: &TsKinds,
) -> Option<String> {
    let upper = var_name.to_ascii_uppercase();
    if !upper.ends_with("_HOST") && !upper.ends_with("_URL") && !upper.ends_with("_API") {
        return None;
    }
    let val = unwrap_ts_expr(val_opt?, k);
    if val.kind_id() != k.call_expression {
        return None;
    }
    let arg = first_ts_string_arg(val, source, k)?;
    if arg.len() >= 2
        && arg.len() <= 64
        && !arg.contains('/')
        && !arg.contains(' ')
        && arg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Some(format!("https://{arg}.internal"));
    }
    None
}

