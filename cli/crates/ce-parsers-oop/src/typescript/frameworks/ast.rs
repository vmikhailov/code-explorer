use super::*;
use crate::typescript::kinds::{TsKinds, kinds_for_node};

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_ast_frameworks(
    tree: &Tree,
    source: &str,
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    flags: &ImportFlags,
    calls: &[CallSite<'_>],
    pf: &mut ParsedFile,
) {
    let root = tree.root_node();
    let next_route = extract_nextjs_route_from_path(ctx.file_path);

    let k = kinds_for_node(root);
    // Top-level scan for Cloudflare Workers `export default { fetch, queue, scheduled }`,
    // Next.js route handlers, and Remix `loader`/`action`.
    let mut cursor = root.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.export_statement {
                handle_export_statement(
                    child,
                    k,
                    source,
                    ctx,
                    project_name,
                    file_id,
                    flags,
                    next_route.as_deref(),
                    pf,
                );
            } else if cid == k.function_declaration {
                if let Some(route) = next_route.as_deref() {
                    maybe_emit_nextjs_handler(child, source, ctx, project_name, file_id, route, pf);
                }
                if flags.remix {
                    maybe_emit_remix_handler(child, source, ctx, project_name, file_id, pf);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    // tRPC router procedures (`pair` nodes where value is `...Procedure...query/mutation/subscription(...)`).
    if flags.trpc || source.contains("Procedure") || source.contains("procedure.") {
        extract_trpc_procedures(root, k, source, ctx, project_name, file_id, pf);
    }

    // Express / Fastify / Hono / Koa cross-file router mount prefixes (`app.use('/api/bundles', bundleRoutes)`).
    if calls.iter().any(|c| matches!(c.method, "use" | "register")) {
        extract_router_mounts(root, k, source, ctx.file_path, file_id, calls, pf);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_export_statement(
    export_node: Node<'_>,
    k: &TsKinds,
    source: &str,
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    flags: &ImportFlags,
    next_route: Option<&str>,
    pf: &mut ParsedFile,
) {
    let mut is_default = false;
    let mut cursor = export_node.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.default_kw {
                is_default = true;
            } else if cid == k.function_declaration {
                if let Some(route) = next_route {
                    maybe_emit_nextjs_handler(
                        child,
                        source,
                        ctx,
                        project_name,
                        file_id,
                        route,
                        pf,
                    );
                }
                if flags.remix {
                    maybe_emit_remix_handler(child, source, ctx, project_name, file_id, pf);
                }
            } else if cid == k.lexical_declaration || cid == k.variable_declaration {
                if let Some(route) = next_route {
                    maybe_emit_nextjs_const_handler(
                        child,
                        k,
                        source,
                        ctx,
                        project_name,
                        file_id,
                        route,
                        pf,
                    );
                }
                if flags.remix {
                    maybe_emit_remix_const_handler(child, k, source, ctx, project_name, file_id, pf);
                }
            } else if is_default
                && let Some(obj) = unwrap_to_object_literal(child, k)
            {
                extract_cloudflare_worker_handlers(
                    obj,
                    k,
                    source,
                    ctx,
                    project_name,
                    file_id,
                    pf,
                );
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

pub(super) fn unwrap_to_object_literal<'a>(mut node: Node<'a>, k: &TsKinds) -> Option<Node<'a>> {
    for _ in 0..4 {
        let nid = node.kind_id();
        if nid == k.object {
            return Some(node);
        } else if nid != 0
            && (nid == k.as_expression
                || nid == k.satisfies_expression
                || nid == k.parenthesized_expression)
        {
            let inner = node
                .child_by_field_name("expression")
                .or_else(|| node.named_child(0))?;
            node = inner;
        } else {
            return None;
        }
    }
    None
}

pub(super) fn extract_cloudflare_worker_handlers(
    obj_node: Node<'_>,
    k: &TsKinds,
    source: &str,
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let mut cursor = obj_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let member = cursor.node();
        let mid = member.kind_id();
        let handler_name = if mid == k.method_definition {
            member
                .child_by_field_name("name")
                .map(|n| node_text_trimmed(n, source))
        } else if mid == k.pair {
            member
                .child_by_field_name("key")
                .map(|n| node_text_trimmed(n, source).trim_matches(|c| matches!(c, '\'' | '"')))
        } else {
            None
        };

        if let Some(hname) = handler_name {
            let entry_kind = match hname {
                "fetch" => Some("cf_worker_fetch"),
                "queue" => Some("cf_worker_queue"),
                "scheduled" => Some("cf_worker_scheduled"),
                "email" => Some("cf_worker_email"),
                "tail" => Some("cf_worker_tail"),
                _ => None,
            };

            if let Some(ekind) = entry_kind {
                let (start_line, end_line) = line_range(member);
                let eid = ids::entrypoint_id(project_name, ekind, hname);
                pf.add_node(
                    ExtractedNode::new(&eid, NodeKind::EntryPoint, format!("CloudflareWorker:{hname}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_line_range(start_line, end_line)
                        .with_prop("entrypoint_kind", json!(ekind))
                        .with_prop("handler", json!(hname))
                        .with_prop("framework", json!("cloudflare-workers"))
                        .with_prop("line", json!(start_line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    file_id,
                    &eid,
                    RelationshipKind::HasEntrypoint,
                ));
                let fn_id = ids::function_id_with_line(ctx.file_path, hname, start_line);
                if pf.nodes.iter().any(|n| n.id == fn_id) {
                    pf.add_edge(ExtractedEdge::new(
                        &eid,
                        &fn_id,
                        RelationshipKind::Triggers,
                    ));
                }
            }
        }

        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

pub(super) fn maybe_emit_nextjs_handler(
    fn_node: Node<'_>,
    source: &str,
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    route: &str,
    pf: &mut ParsedFile,
) {
    let Some(name_node) = fn_node.child_by_field_name("name") else {
        return;
    };
    let fn_name = node_text_trimmed(name_node, source);
    let http_method = match fn_name {
        "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS" => fn_name,
        n if n.eq_ignore_ascii_case("handler") => "API",
        _ => return,
    };
    let (start_line, _) = line_range(fn_node);
    emit_route_endpoint(
        pf,
        ctx.file_path,
        project_name,
        file_id,
        http_method,
        route,
        "nextjs",
        fn_name,
        start_line,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn maybe_emit_nextjs_const_handler(
    decl_node: Node<'_>,
    k: &TsKinds,
    source: &str,
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    route: &str,
    pf: &mut ParsedFile,
) {
    let mut cursor = decl_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.variable_declarator
            && let Some(name_node) = child.child_by_field_name("name") {
                let fn_name = node_text_trimmed(name_node, source);
                if matches!(
                    fn_name,
                    "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS"
                ) {
                    let (start_line, _) = line_range(child);
                    emit_route_endpoint(
                        pf,
                        ctx.file_path,
                        project_name,
                        file_id,
                        fn_name,
                        route,
                        "nextjs",
                        fn_name,
                        start_line,
                    );
                }
            }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

pub(super) fn maybe_emit_remix_handler(
    fn_node: Node<'_>,
    source: &str,
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let Some(name_node) = fn_node.child_by_field_name("name") else {
        return;
    };
    let fn_name = node_text_trimmed(name_node, source);
    let http_method = match fn_name {
        "loader" | "clientLoader" => "GET",
        "action" | "clientAction" => "POST",
        _ => return,
    };
    let (start_line, _) = line_range(fn_node);
    let route = format!("/{fn_name}");
    emit_route_endpoint(
        pf,
        ctx.file_path,
        project_name,
        file_id,
        http_method,
        &route,
        "remix",
        fn_name,
        start_line,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn maybe_emit_remix_const_handler(
    decl_node: Node<'_>,
    k: &TsKinds,
    source: &str,
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let mut cursor = decl_node.walk();
    if !cursor.goto_first_child() {
        return;
    }
    loop {
        let child = cursor.node();
        if child.kind_id() == k.variable_declarator
            && let Some(name_node) = child.child_by_field_name("name") {
                let fn_name = node_text_trimmed(name_node, source);
                let http_method = match fn_name {
                    "loader" | "clientLoader" => Some("GET"),
                    "action" | "clientAction" => Some("POST"),
                    _ => None,
                };
                if let Some(method) = http_method {
                    let (start_line, _) = line_range(child);
                    emit_route_endpoint(
                        pf,
                        ctx.file_path,
                        project_name,
                        file_id,
                        method,
                        &format!("/{fn_name}"),
                        "remix",
                        fn_name,
                        start_line,
                    );
                }
            }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_route_endpoint(
    pf: &mut ParsedFile,
    file_path: &str,
    project_name: &str,
    file_id: &str,
    http_method: &str,
    route: &str,
    framework: &str,
    handler: &str,
    line: u32,
) {
    let ep_id = ids::endpoint_id(project_name, http_method, route);
    pf.add_node(
        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method}:{route}"))
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("http_method", json!(http_method))
            .with_prop("route", json!(route))
            .with_prop("framework", json!(framework))
            .with_prop("handler", json!(handler))
            .with_prop("line", json!(line))
            .with_prop("start_line", json!(line)),
    );
    pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
    let fn_id = ids::function_id_with_line(file_path, handler, line);
    if pf.nodes.iter().any(|n| n.id == fn_id) {
        pf.add_edge(ExtractedEdge::new(&ep_id, &fn_id, RelationshipKind::Triggers));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn extract_trpc_procedures(
    root: Node<'_>,
    k: &TsKinds,
    source: &str,
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    walk_preorder(root, |node| {
        if node.kind_id() != k.pair {
            return;
        }
        let Some(key_node) = node.child_by_field_name("key") else {
            return;
        };
        let Some(val_node) = node.child_by_field_name("value") else {
            return;
        };
        if val_node.kind_id() != k.call_expression {
            return;
        }
        let Some(func_node) = val_node.child_by_field_name("function") else {
            return;
        };
        if func_node.kind_id() != k.member_expression {
            return;
        }
        let Some(prop_node) = func_node.child_by_field_name("property") else {
            return;
        };
        let prop_name = node_text_trimmed(prop_node, source);
        if !matches!(prop_name, "query" | "mutation" | "subscription") {
            return;
        }
        let Some(obj_node) = func_node.child_by_field_name("object") else {
            return;
        };
        let obj_text = node_text(obj_node, source);
        if !obj_text.contains("Procedure")
            && !obj_text.contains("procedure")
            && !obj_text.contains(".input(")
        {
            return;
        }

        let proc_name = node_text_trimmed(key_node, source)
            .trim_matches(|c| matches!(c, '\'' | '"' | '`'));
        if proc_name.is_empty() {
            return;
        }
        let kind = prop_name.to_ascii_uppercase();
        let route = format!("/trpc/{proc_name}");
        let (line, _) = start_position_1based(node);
        let ep_id = ids::endpoint_id(project_name, &kind, &route);
        pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{kind} {route}"))
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_prop("http_method", json!(kind))
                .with_prop("protocol", json!("tRPC"))
                .with_prop("route", json!(route))
                .with_prop("framework", json!("trpc"))
                .with_prop("line", json!(line))
                .with_prop("start_line", json!(line)),
        );
        pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
    });
}

// ============================================================================
// Helper Utilities
// ============================================================================

pub(super) fn short_decorator_name(raw: &str) -> &str {
    let trimmed = raw.trim().trim_start_matches('@');
    trimmed.rsplit('.').next().unwrap_or(trimmed)
}

pub(super) fn extract_first_string(dec: &DecoratorSite<'_>) -> Option<String> {
    dec.args
        .first()
        .and_then(|a| a.string_value.as_ref())
        .filter(|s| !s.is_empty())
        .cloned()
}

pub(super) fn extract_first_string_or_array_item(dec: &DecoratorSite<'_>) -> Option<String> {
    if let Some(s) = extract_first_string(dec) {
        return Some(s);
    }
    let raw = dec.args.first()?.raw.trim();
    if let Some(inner) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let first = inner.split(',').next()?.trim();
        let clean = first.trim_matches(|c| matches!(c, '\'' | '"' | '`'));
        if !clean.is_empty() {
            return Some(clean.to_owned());
        }
    }
    None
}

pub(super) fn extract_route_arg(dec: &DecoratorSite<'_>) -> Option<String> {
    if let Some(s) = extract_first_string(dec) {
        return Some(s);
    }
    if let Some(p) = extract_object_prop_from_args(dec, "path") {
        return Some(p);
    }
    dec.args
        .first()
        .map(|a| a.raw.trim().trim_matches(|c| matches!(c, '\'' | '"' | '`')))
        .filter(|s| !s.is_empty() && !s.starts_with('{') && !s.starts_with('[') && s.len() <= 120)
        .map(str::to_owned)
}

pub(super) fn extract_object_prop_from_args(dec: &DecoratorSite<'_>, prop: &str) -> Option<String> {
    for arg in &dec.args {
        if let Some(val) = extract_object_prop_from_raw(arg.raw, prop) {
            return Some(val);
        }
    }
    None
}

/// Lightweight zero-regex extraction of `prop: 'value'` or `prop: "value"` from a JS/TS object literal snippet.
pub(super) fn extract_object_prop_from_raw(raw: &str, prop: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let prop_bytes = prop.as_bytes();
    if bytes.len() < prop_bytes.len() + 3 {
        return None;
    }

    let mut search_from = 0usize;
    while let Some(rel) = raw[search_from..].find(prop) {
        let idx = search_from + rel;
        search_from = idx + prop.len();

        // Check left boundary (must not be preceded by identifier char).
        if idx > 0 {
            let prev = bytes[idx - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'$' {
                continue;
            }
        }

        let after_prop = &raw[idx + prop.len()..];
        let after_quote = after_prop.trim_start_matches(['\'', '"']);
        let trimmed = after_quote.trim_start();
        let Some(rest) = trimmed.strip_prefix(':') else {
            continue;
        };
        let val_start = rest.trim_start();
        let first_ch = val_start.chars().next()?;
        if matches!(first_ch, '\'' | '"' | '`') {
            let inner = &val_start[first_ch.len_utf8()..];
            if let Some(end) = inner.find(first_ch) {
                let val = &inner[..end];
                if !val.is_empty() {
                    return Some(val.to_owned());
                }
            }
        }
    }
    None
}

pub(super) fn clean_identifier(raw: &str) -> &str {
    let trimmed = raw
        .trim()
        .trim_matches(|c| matches!(c, '\'' | '"' | '`' | '(' | ')'));
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
    {
        trimmed
    } else {
        ""
    }
}

pub(super) fn extract_new_constructor_name(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("new ")?.trim_start();
    let ident_end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
        .unwrap_or(rest.len());
    let name = &rest[..ident_end];
    (!name.is_empty()).then_some(name)
}

/// Extracts `<BINDING>` from `env.<BINDING>`, `this.env.<BINDING>`, `c.env.<BINDING>`, etc.
pub(super) fn extract_cf_service_binding(receiver: &str) -> Option<&str> {
    let after_env = receiver
        .strip_prefix("env.")
        .or_else(|| receiver.split_once(".env.").map(|(_, r)| r))?;
    let binding = after_env.split('.').next()?.trim();
    if binding.is_empty()
        || !binding
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    // Skip obvious non-service-binding helpers if any.
    if matches!(binding, "fetch" | "ASSETS") {
        return None;
    }
    Some(binding)
}

pub(super) fn infer_table_from_repo_receiver(receiver: &str) -> Option<String> {
    let seg = receiver.rsplit('.').next().unwrap_or(receiver).trim();
    let lower = seg.to_ascii_lowercase();
    let stripped = lower
        .strip_suffix("repository")
        .or_else(|| lower.strip_suffix("repo"))?;
    let clean = stripped.trim_matches('_');
    if clean.len() >= 2 {
        Some(clean.to_owned())
    } else {
        None
    }
}

pub(super) fn extract_nextjs_route_from_path(rel_path: &str) -> Option<String> {
    let norm = rel_path.replace('\\', "/");
    let norm_trimmed = norm.trim_matches('/');
    let lower = norm_trimmed.to_ascii_lowercase();

    // 1. App Router: app/**/route.(ts|tsx|js|jsx|mjs|cjs)
    let after_app = if lower.starts_with("app/") {
        Some(&norm_trimmed["app/".len()..])
    } else {
        lower
            .find("/app/")
            .map(|idx| &norm_trimmed[idx + "/app/".len()..])
    };
    if let Some(after) = after_app {
        let (dir, fname) = match after.rsplit_once('/') {
            Some((d, f)) => (d, f),
            None => ("", after),
        };
        if fname.to_ascii_lowercase().starts_with("route.") {
            let segments: Vec<&str> = dir
                .split('/')
                .filter(|s| {
                    !s.is_empty()
                        && !(s.starts_with('(') && s.ends_with(')'))
                        && !s.starts_with('@')
                })
                .collect();
            return Some(if segments.is_empty() {
                "/".to_owned()
            } else {
                format!("/{}", segments.join("/"))
            });
        }
    }

    // 2. Pages Router: pages/api/**/*.(ts|tsx|js|jsx)
    let after_pages = if lower.starts_with("pages/api/") {
        Some(&norm_trimmed["pages/".len()..])
    } else {
        lower
            .find("/pages/api/")
            .map(|idx| &norm_trimmed[idx + "/pages/".len()..])
    };
    if let Some(after) = after_pages {
        let without_ext = match after.rsplit_once('.') {
            Some((stem, _)) => stem,
            None => after,
        };
        let clean = without_ext
            .strip_suffix("/index")
            .unwrap_or(without_ext);
        return Some(format!("/{}", clean.trim_start_matches('/')));
    }

    None
}

fn is_mount_router_receiver(recv: &str) -> bool {
    let last = recv.rsplit('.').next().unwrap_or(recv);
    last.eq_ignore_ascii_case("app")
        || last.eq_ignore_ascii_case("router")
        || last.eq_ignore_ascii_case("server")
        || last.eq_ignore_ascii_case("fastify")
        || last.eq_ignore_ascii_case("hono")
        || last.eq_ignore_ascii_case("api")
        || last.eq_ignore_ascii_case("routes")
        || last.to_ascii_lowercase().ends_with("router")
        || last.to_ascii_lowercase().ends_with("app")
}

fn resolve_relative_import_stem(from_file: &str, spec: &str) -> Option<String> {
    let clean_spec = spec.trim().trim_matches(|c| matches!(c, '\'' | '"' | '`'));
    if clean_spec.is_empty() {
        return None;
    }
    let norm_file = from_file.replace('\\', "/");
    let base_dir = norm_file.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let raw_joined = if clean_spec.starts_with('.') {
        if base_dir.is_empty() {
            clean_spec.to_owned()
        } else {
            format!("{base_dir}/{clean_spec}")
        }
    } else if clean_spec.starts_with("src/") {
        let proj_root = norm_file
            .find("/src/")
            .map(|i| &norm_file[..i])
            .unwrap_or(base_dir);
        if proj_root.is_empty() {
            clean_spec.to_owned()
        } else {
            format!("{proj_root}/{clean_spec}")
        }
    } else {
        return None;
    };

    let mut stack: Vec<&str> = Vec::new();
    for seg in raw_joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            s => stack.push(s),
        }
    }
    if stack.is_empty() {
        return None;
    }
    let mut joined = stack.join("/");
    for ext in [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"] {
        if let Some(stripped) = joined.strip_suffix(ext) {
            joined = stripped.to_owned();
            break;
        }
    }
    Some(joined)
}

fn collect_local_import_bindings<'a>(
    root: Node<'_>,
    k: &TsKinds,
    source: &'a str,
    from_file: &str,
) -> FxHashMap<&'a str, String> {
    let mut map: FxHashMap<&'a str, String> = FxHashMap::default();
    let mut cursor = root.walk();
    if !cursor.goto_first_child() {
        return map;
    }
    loop {
        let stmt = cursor.node();
        let sid = stmt.kind_id();
        if sid == k.import_statement {
            if let Some(src_node) = stmt.child_by_field_name("source")
                && let Some(stem) = resolve_relative_import_stem(from_file, node_text(src_node, source))
            {
                walk_preorder(stmt, |n| {
                    if n.id() != src_node.id() && n.kind_id() == k.identifier {
                        let ident = node_text_trimmed(n, source);
                        if !ident.is_empty() {
                            map.insert(ident, stem.clone());
                        }
                    }
                });
            }
        } else if sid == k.lexical_declaration || sid == k.variable_declaration {
            walk_preorder(stmt, |n| {
                if n.kind_id() == k.variable_declarator
                    && let Some(name_node) = n.child_by_field_name("name")
                    && name_node.kind_id() == k.identifier
                    && let Some(val_node) = n.child_by_field_name("value")
                    && val_node.kind_id() == k.call_expression
                    && let Some(fn_node) = val_node.child_by_field_name("function")
                    && node_text_trimmed(fn_node, source) == "require"
                    && let Some(args) = val_node.child_by_field_name("arguments")
                    && let Some(arg0) = args.named_child(0)
                    && (arg0.kind_id() == k.string || arg0.kind_id() == k.template_string)
                    && let Some(stem) = resolve_relative_import_stem(from_file, node_text(arg0, source))
                {
                    let ident = node_text_trimmed(name_node, source);
                    if !ident.is_empty() {
                        map.insert(ident, stem);
                    }
                }
            });
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    map
}

fn extract_inline_require_spec(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix("require")?.trim();
    let inner = inner.strip_prefix('(')?.strip_suffix(')')?.trim();
    if (inner.starts_with('\'') && inner.ends_with('\''))
        || (inner.starts_with('"') && inner.ends_with('"'))
        || (inner.starts_with('`') && inner.ends_with('`'))
    {
        Some(&inner[1..inner.len() - 1])
    } else {
        None
    }
}

fn extract_router_mounts(
    root: Node<'_>,
    k: &TsKinds,
    source: &str,
    from_file: &str,
    file_id: &str,
    calls: &[CallSite<'_>],
    pf: &mut ParsedFile,
) {
    let import_map = collect_local_import_bindings(root, k, source, from_file);
    let mut mounts: Vec<serde_json::Value> = Vec::new();
    let mut seen: FxHashSet<(String, String)> = FxHashSet::default();

    for call in calls {
        if !is_mount_router_receiver(call.receiver) {
            continue;
        }
        if call.method == "use" && !call.args.is_empty() {
            // Either `app.use('/prefix', ...routers)` or `app.use(router)`
            let (prefix, start_idx) = if let Some(s) = call.args[0].string_value.as_deref() {
                if s.starts_with('/') && !s.contains("${") {
                    (normalize_http_route("", s), 1usize)
                } else {
                    continue;
                }
            } else {
                ("/".to_owned(), 0usize)
            };

            for arg in &call.args[start_idx..] {
                let target_stem = if let Some(spec) = extract_inline_require_spec(arg.raw) {
                    resolve_relative_import_stem(from_file, spec)
                } else {
                    let ident = arg.raw.trim();
                    let root_ident = ident.split(['.', '(']).next().unwrap_or(ident).trim();
                    import_map.get(root_ident).cloned()
                };
                if let Some(stem) = target_stem
                    && seen.insert((stem.clone(), prefix.clone()))
                {
                    mounts.push(json!({ "target": stem, "prefix": prefix }));
                }
            }
        } else if call.method == "register" && call.args.len() >= 2 {
            // Fastify `app.register(pluginRoutes, { prefix: '/api/v1' })`
            let ident = call.args[0].raw.trim();
            let root_ident = ident.split(['.', '(']).next().unwrap_or(ident).trim();
            if let Some(stem) = import_map.get(root_ident)
                && let Some(prefix_raw) = super::extract_object_prop_from_raw(call.args[1].raw, "prefix")
                && prefix_raw.starts_with('/')
            {
                let prefix = normalize_http_route("", &prefix_raw);
                if seen.insert((stem.clone(), prefix.clone())) {
                    mounts.push(json!({ "target": stem, "prefix": prefix }));
                }
            }
        }
    }

    if !mounts.is_empty()
        && let Some(file_node) = pf.nodes.iter_mut().find(|n| n.id == file_id)
    {
        file_node.set_prop("route_mounts", serde_json::Value::Array(mounts));
    }
}

// ============================================================================
// 6. GraphQLParser (.graphql, .gql)
// ============================================================================

