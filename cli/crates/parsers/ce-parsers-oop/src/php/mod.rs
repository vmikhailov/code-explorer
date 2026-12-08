use std::sync::LazyLock;

use ce_parsers_shared::{
    child_by_field_text, emit_uast_scopes, extract_file_node, first_child_of_kind_id, ids,
    is_test_file_path, line_range, node_text_trimmed, normalize_http_route, parse_tree,
    start_position_1based, CallArg, CallSite, DataStoreRule, DeclarativeExtension,
    ExtensionRegistry, ExtractedEdge, ExtractedNode, HttpRouteRule, LanguageParser, MessagingRule,
    NodeKind, OutboundHttpRule, ParseContext, ParseResult, ParsedFile, RelationshipKind,
    SemanticContext, SqlSinkRule, UnresolvedRef,
};
use ce_uast::UastArena;
use regex::Regex;
use rustc_hash::FxHashSet;
use serde_json::json;
use tree_sitter::{Language, Node};

static PHP_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_php::LANGUAGE_PHP.into());

static PHP_EXTENSIONS: LazyLock<ExtensionRegistry> = LazyLock::new(build_php_extensions);

static ROUTE_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?is)(?:@(?:[A-Za-z0-9_\\]*Route)|#\[\s*(?:[A-Za-z0-9_\\]*Route))\s*\(\s*(?:(?:path|value)\s*[:=]\s*)?['"]([^'"]+)['"]([^)]*)\)"#,
    )
    .expect("valid PHP route attr regex")
});

static ROUTE_METHODS_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)methods\s*[:=]\s*(?:\{|\[)\s*['"](GET|POST|PUT|DELETE|PATCH|OPTIONS|HEAD)['"]"#)
        .expect("valid PHP route methods regex")
});

static DOCTRINE_TABLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)(?:@(?:ORM\\)?Table|#\[\s*(?:ORM\\)?Table)\s*\(\s*(?:name\s*[:=]\s*)?['"]([A-Za-z0-9_]+)['"]"#)
        .expect("valid Doctrine Table regex")
});

static DOCTRINE_ENTITY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:@(?:ORM\\)?Entity|#\[\s*(?:ORM\\)?Entity)\b"#)
        .expect("valid Doctrine Entity regex")
});

static ELOQUENT_TABLE_PROP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:protected|public|private|var)\s+\$(?:table|_name|_tableName)\s*=\s*['"]([A-Za-z0-9_]+)['"]"#)
        .expect("valid Eloquent table property regex")
});

/// Tree-sitter PHP parser (`.php`, `.phtml`, `.inc`) with full Scope, Parameter, CallLiteral,
/// and declarative framework/library extensions (Laravel, Symfony, Doctrine, WordPress, PDO/mysqli,
/// Guzzle/Http, Predis/PhpRedis).
pub struct PhpParser;

impl LanguageParser for PhpParser {
    fn name(&self) -> &'static str {
        "php"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["php", "phtml", "inc"]
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::PHP_SEMANTIC_PROFILE
    }

    fn runtime_family(&self) -> u8 {
        7
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf =
            ParsedFile::new(ctx.file_path, self.name()).with_semantic_profile(self.semantic_profile());
        pf.add_node(extract_file_node(ctx, self.name()));

        let tree = parse_tree(&PHP_LANGUAGE, ctx.source, self.name())?;
        let src = ctx.source;
        let file_id = ctx.file_id();
        let is_test = is_php_test_file(ctx.file_path);
        let project_name = ctx.project_name.unwrap_or(ctx.file_path);

        let mut walk_ctx = PhpWalkCtx {
            file_path: ctx.file_path,
            file_id: &file_id,
            project_name,
            src,
            is_test,
            namespace: None,
            imports: Vec::new(),
            calls: Vec::new(),
            seen_tables: FxHashSet::default(),
            seen_scope_ids: FxHashSet::default(),
            uast_arena: UastArena::with_capacity(128),
            pf: &mut pf,
        };

        walk_php_node(tree.root_node(), None, None, "", &mut walk_ctx);

        // Apply declarative PHP semantic extensions (Laravel, Symfony, WordPress, PDO/mysqli, Guzzle, Redis).
        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name,
            imports: &walk_ctx.imports,
            project_packages: ctx.project_packages,
            is_test,
        };
        PHP_EXTENSIONS.apply_calls(&walk_ctx.calls, &sem_ctx, walk_ctx.pf);

        // Handle WordPress `register_rest_route('ns', '/route', ...)` and Laravel `DB::table('...')`.
        apply_php_special_calls(&walk_ctx.calls, ctx.file_path, project_name, is_test, walk_ctx.pf);

        Ok(pf)
    }
}

struct PhpWalkCtx<'a, 'pf> {
    file_path: &'a str,
    file_id: &'a str,
    project_name: &'a str,
    src: &'a str,
    is_test: bool,
    namespace: Option<String>,
    imports: Vec<String>,
    calls: Vec<CallSite<'a>>,
    seen_tables: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    uast_arena: UastArena,
    pf: &'pf mut ParsedFile,
}

fn is_php_test_file(rel_path: &str) -> bool {
    if is_test_file_path(rel_path) {
        return true;
    }
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let file_name = lower.rsplit('/').next().unwrap_or(&lower);
    file_name.ends_with("test.php") || file_name.ends_with("tests.php")
}

fn walk_php_node<'a>(
    node: Node<'a>,
    current_type_id: Option<&str>,
    current_fn_id: Option<&str>,
    class_route_prefix: &str,
    ctx: &mut PhpWalkCtx<'a, '_>,
) {
    let k = kinds();
    let kid = node.kind_id();
    if kid == k.namespace_definition {
        if let Some(ns_name) = child_by_field_text(node, "name", ctx.src) {
            if !ns_name.is_empty() {
                ctx.namespace = Some(ns_name.to_string());
            }
        } else if let Some(ns_node) = first_child_of_kind_id(node, k.namespace_name) {
            let ns_name = node_text_trimmed(ns_node, ctx.src);
            if !ns_name.is_empty() {
                ctx.namespace = Some(ns_name.to_string());
            }
        }
    } else if kid == k.namespace_use_declaration {
        let (line, _) = line_range(node);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.kind_id() == k.namespace_use_clause {
                let raw = node_text_trimmed(child, ctx.src);
                let target = raw
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_start_matches('\\');
                if !target.is_empty() {
                    ctx.imports.push(target.replace('\\', "/"));
                    ctx.pf.add_unresolved(
                        UnresolvedRef::new(ctx.file_id, target, RelationshipKind::DependsOn)
                            .with_line(line),
                    );
                }
            }
        }
        return;
    } else if kid == k.include_expression
        || kid == k.include_once_expression
        || kid == k.require_expression
        || kid == k.require_once_expression
    {
        let (line, _) = line_range(node);
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if let Some(s) = extract_php_string_literal(child, ctx.src)
                && !s.is_empty() {
                    ctx.imports.push(s.clone());
                    ctx.pf.add_unresolved(
                        UnresolvedRef::new(ctx.file_id, &s, RelationshipKind::DependsOn)
                            .with_line(line),
                    );
                }
        }
    } else if kid == k.class_declaration
        || kid == k.interface_declaration
        || kid == k.trait_declaration
        || kid == k.enum_declaration
    {
        let name = child_by_field_text(node, "name", ctx.src)
            .or_else(|| first_child_of_kind_id(node, k.name).map(|n| node_text_trimmed(n, ctx.src)))
            .unwrap_or("");
        if !name.is_empty() {
            let qualified = qualify_php_name(ctx.namespace.as_deref(), name);
            let type_id = ids::type_id(ctx.file_path, &qualified);
            let (start_line, end_line) = line_range(node);
            let type_kind = if kid == k.interface_declaration {
                "interface"
            } else if kid == k.trait_declaration {
                "trait"
            } else if kid == k.enum_declaration {
                "enum"
            } else {
                "class"
            };

            let mut type_node = ExtractedNode::new(&type_id, NodeKind::Type, name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("php")
                .with_symbol(&qualified)
                .with_line_range(start_line, end_line)
                .with_prop("type_kind", json!(type_kind))
                .with_prop("is_test", json!(ctx.is_test));

            let mut base_classes = Vec::new();
            extract_php_inheritance(node, &type_id, ctx.src, ctx.pf, &mut base_classes);

            // Inspect PHP8 attributes and preceding PHPDoc block for Symfony #[Route] and Doctrine #[ORM\Entity]/#[ORM\Table].
            let header_meta = collect_php_header_metadata(node, ctx.src);
            let mut new_route_prefix = String::new();
            if let Some((route, _)) = extract_route_from_meta(&header_meta) {
                new_route_prefix = route;
            }

            // Doctrine ORM entity / Eloquent Model -> Table + PersistedIn
            let class_text = node_text_trimmed(node, ctx.src);
            let bound_table = detect_php_entity_table(name, &base_classes, &header_meta, class_text);
            if let Some(ref tbl) = bound_table {
                type_node = type_node.with_prop("role", json!("Entity"));
                if !ctx.is_test {
                    let tid = ids::table_id(tbl);
                    if ctx.seen_tables.insert(tid.clone()) {
                        ctx.pf.add_node(
                            ExtractedNode::new(&tid, NodeKind::Table, tbl)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language("sql"),
                        );
                    }
                    ctx.pf.add_edge(ExtractedEdge::new(
                        &type_id,
                        &tid,
                        RelationshipKind::PersistedIn,
                    ));
                }
            } else if name.ends_with("Controller")
                || base_classes.iter().any(|b| b.contains("Controller"))
            {
                type_node = type_node.with_prop("role", json!("Controller"));
            }

            ctx.pf.add_node(type_node);
            ctx.pf.add_edge(ExtractedEdge::new(
                ctx.file_id,
                &type_id,
                RelationshipKind::Contains,
            ));

            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                walk_php_node(
                    child,
                    Some(&type_id),
                    None,
                    &new_route_prefix,
                    ctx,
                );
            }
            return;
        }
    } else if kid == k.function_definition || kid == k.method_declaration {
        let name = child_by_field_text(node, "name", ctx.src)
            .or_else(|| first_child_of_kind_id(node, k.name).map(|n| node_text_trimmed(n, ctx.src)))
            .unwrap_or("");
        if !name.is_empty() {
            let (start_line, end_line) = line_range(node);
            let fn_id = ids::function_id_with_line(ctx.file_path, name, start_line);
            let body_opt = child_by_kind_or_field(node, "body", k.compound_statement);
            let uast_scope_res = body_opt.map(|body| {
                ctx.uast_arena.clear();
                let uast_root =
                    uast::convert_php_body_to_uast(&mut ctx.uast_arena, body, ctx.src);
                ce_uast::enricher::analyze_function_body_scopes(
                    &ctx.uast_arena,
                    uast_root,
                    ctx.src,
                )
            });
            let cc = uast_scope_res
                .as_ref()
                .map(|r| r.metrics.cyclomatic_complexity)
                .unwrap_or(1);
            let fn_is_test = ctx.is_test || name.starts_with("test");

            let mut fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name)
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language("php")
                .with_line_range(start_line, end_line)
                .with_complexity(cc)
                .with_prop("is_test", json!(fn_is_test));

            if let Some(vis) = extract_php_visibility(node, ctx.src) {
                fn_node = fn_node.with_visibility(vis);
            }

            let param_count =
                extract_php_parameters(node, &fn_id, name, fn_is_test, ctx.file_path, ctx.src, ctx.pf);
            fn_node = fn_node.with_prop("parameter_count", json!(param_count));

            ctx.pf.add_node(fn_node);
            if let Some(tid) = current_type_id {
                ctx.pf
                    .add_edge(ExtractedEdge::new(tid, &fn_id, RelationshipKind::HasMethod));
            } else {
                ctx.pf.add_edge(ExtractedEdge::new(
                    ctx.file_id,
                    &fn_id,
                    RelationshipKind::Contains,
                ));
            }

            // Symfony #[Route('/path', methods: ['GET'])] / PHPDoc @Route
            if !fn_is_test {
                let header_meta = collect_php_header_metadata(node, ctx.src);
                if let Some((raw_route, http_method)) = extract_route_from_meta(&header_meta) {
                    let full_route = normalize_http_route(class_route_prefix, &raw_route);
                    let ep_id = ids::endpoint_id(ctx.project_name, &http_method, &full_route);
                    ctx.pf.add_node(
                        ExtractedNode::new(
                            &ep_id,
                            NodeKind::Endpoint,
                            format!("{http_method}:{full_route}"),
                        )
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("http_method", json!(http_method))
                        .with_prop("route", json!(full_route))
                        .with_prop("framework", json!("symfony"))
                        .with_prop("line", json!(start_line)),
                    );
                    ctx.pf.add_edge(ExtractedEdge::new(
                        &fn_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }

            if let Some(ref scope_res) = uast_scope_res {
                emit_uast_scopes(
                    ctx.pf,
                    ctx.file_path,
                    &fn_id,
                    &scope_res.scopes,
                    fn_is_test,
                    &mut ctx.seen_scope_ids,
                );
            }

            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                walk_php_node(
                    child,
                    current_type_id,
                    Some(&fn_id),
                    class_route_prefix,
                    ctx,
                );
            }
            return;
        }
    } else if kid == k.function_call_expression
        || kid == k.member_call_expression
        || kid == k.nullsafe_member_call_expression
        || kid == k.scoped_call_expression
    {
        let enclosing_id = current_fn_id.unwrap_or(ctx.file_id);
        let (receiver, method) = extract_php_call_parts(node, ctx.src);
        let cleaned = method.rsplit('\\').next().unwrap_or(method).trim();
        let (line, _) = line_range(node);
        let (_, col) = start_position_1based(node);

        if !cleaned.is_empty() {
            if let Some(caller_id) = current_fn_id {
                ctx.pf.add_unresolved(
                    UnresolvedRef::new(caller_id, cleaned, RelationshipKind::Calls)
                        .with_line(line),
                );
            }

            let full_callee = node_text_trimmed(node, ctx.src)
                .split('(')
                .next()
                .unwrap_or(cleaned)
                .trim();

            let args = extract_php_call_args(node, ctx.src);
            // C# PhpFileParser does not emit CallLiteral nodes.

            ctx.calls.push(CallSite {
                receiver,
                method: cleaned,
                full_callee,
                args,
                line,
                col,
                enclosing_id: enclosing_id.to_owned(),
            });
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_php_node(
            child,
            current_type_id,
            current_fn_id,
            class_route_prefix,
            ctx,
        );
    }
}

fn child_by_kind_or_field<'a>(node: Node<'a>, field: &str, kind_id: u16) -> Option<Node<'a>> {
    node.child_by_field_name(field)
        .or_else(|| first_child_of_kind_id(node, kind_id))
}

fn extract_php_visibility(node: Node<'_>, src: &str) -> Option<&'static str> {
    let k = kinds();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind_id() == k.visibility_modifier {
            let t = node_text_trimmed(child, src);
            return match t {
                "public" => Some("public"),
                "protected" => Some("protected"),
                "private" => Some("private"),
                _ => None,
            };
        }
    }
    None
}

fn extract_php_parameters(
    fn_node: Node<'_>,
    fn_id: &str,
    fn_name: &str,
    is_test: bool,
    file_path: &str,
    src: &str,
    pf: &mut ParsedFile,
) -> usize {
    let k = kinds();
    let Some(params_node) = child_by_kind_or_field(fn_node, "parameters", k.formal_parameters)
    else {
        return 0;
    };
    let mut count = 0usize;
    let mut cursor = params_node.walk();
    for child in params_node.children(&mut cursor) {
        let cid = child.kind_id();
        if cid == k.simple_parameter
            || cid == k.variadic_parameter
            || cid == k.property_promotion_parameter
        {
            let raw_name = child_by_field_text(child, "name", src)
                .or_else(|| {
                    first_child_of_kind_id(child, k.variable_name)
                        .map(|n| node_text_trimmed(n, src))
                })
                .unwrap_or("");
            let param_name = raw_name.trim_start_matches('$').trim();
            if param_name.is_empty() {
                continue;
            }
            // C# PhpFileParser does not emit Parameter nodes.
            let _ = (&pf, file_path, fn_id, fn_name, is_test);
            count += 1;
        }
    }
    count
}

fn extract_php_call_parts<'a>(node: Node<'a>, src: &'a str) -> (&'a str, &'a str) {
    let k = kinds();
    let nid = node.kind_id();
    if nid == k.scoped_call_expression {
        let scope = child_by_field_text(node, "scope", src).unwrap_or("");
        let name = child_by_field_text(node, "name", src).unwrap_or("");
        (scope, name)
    } else if nid == k.member_call_expression || nid == k.nullsafe_member_call_expression {
        let obj = child_by_field_text(node, "object", src).unwrap_or("");
        let name = child_by_field_text(node, "name", src).unwrap_or("");
        (obj, name)
    } else {
        let func = child_by_field_text(node, "function", src)
            .or_else(|| child_by_field_text(node, "name", src))
            .unwrap_or("");
        ("", func)
    }
}

fn extract_php_call_args<'a>(call_node: Node<'a>, src: &'a str) -> Vec<CallArg<'a>> {
    let k = kinds();
    let Some(args_node) = child_by_kind_or_field(call_node, "arguments", k.arguments) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut cursor = args_node.walk();
    for child in args_node.children(&mut cursor) {
        if child.kind_id() != k.argument {
            continue;
        }
        if out.len() >= 6 {
            break;
        }
        // Unwrap the value node inside `argument` (may have a named arg label before `:`).
        let val_node = child
            .named_child(child.named_child_count().saturating_sub(1))
            .unwrap_or(child);
        let raw = node_text_trimmed(val_node, src);
        let string_value = extract_php_string_literal(val_node, src);
        let vid = val_node.kind_id();
        let is_numeric = vid == k.integer || vid == k.float;
        out.push(CallArg {
            raw,
            string_value,
            is_numeric,
        });
    }
    out
}

fn extract_php_string_literal(node: Node<'_>, src: &str) -> Option<String> {
    let k = kinds();
    let nid = node.kind_id();
    if nid == k.string || nid == k.encapsed_string {
        let raw = node_text_trimmed(node, src);
        if raw.len() >= 2
            && ((raw.starts_with('\'') && raw.ends_with('\''))
                || (raw.starts_with('"') && raw.ends_with('"')))
        {
            Some(raw[1..raw.len() - 1].to_owned())
        } else {
            Some(raw.to_owned())
        }
    } else if nid == k.heredoc || nid == k.nowdoc {
        first_child_of_kind_id(node, k.heredoc_body)
            .or_else(|| first_child_of_kind_id(node, k.nowdoc_body))
            .map(|body| node_text_trimmed(body, src).to_owned())
    } else {
        None
    }
}

fn collect_php_header_metadata(node: Node<'_>, src: &str) -> String {
    let k = kinds();
    let mut meta = String::new();
    // 1. PHP 8 attributes inside the declaration node itself (`attribute_list` children).
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind_id() == k.attribute_list {
            meta.push_str(node_text_trimmed(child, src));
            meta.push('\n');
        }
    }
    // 2. Immediately preceding docblock / comment sibling.
    if let Some(prev) = node.prev_sibling()
        && prev.kind_id() == k.comment {
            meta.push_str(node_text_trimmed(prev, src));
        }
    meta
}

fn extract_route_from_meta(meta: &str) -> Option<(String, String)> {
    let cap = ROUTE_ATTR_RE.captures(meta)?;
    let path = cap.get(1)?.as_str().trim().to_owned();
    let rest = cap.get(2).map(|m| m.as_str()).unwrap_or("");
    let method = ROUTE_METHODS_RE
        .captures(rest)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_ascii_uppercase())
        .unwrap_or_else(|| "GET".to_owned());
    Some((path, method))
}

fn detect_php_entity_table(
    class_name: &str,
    base_classes: &[String],
    header_meta: &str,
    class_text: &str,
) -> Option<String> {
    if let Some(cap) = DOCTRINE_TABLE_RE.captures(header_meta) {
        return Some(cap.get(1)?.as_str().to_owned());
    }
    if DOCTRINE_ENTITY_RE.is_match(header_meta) {
        return Some(to_snake_case(class_name));
    }
    let is_eloquent = base_classes.iter().any(|b| {
        let short = b.rsplit('\\').next().unwrap_or(b);
        matches!(short, "Model" | "Authenticatable" | "Pivot" | "Zend_Db_Table")
    });
    if let Some(cap) = ELOQUENT_TABLE_PROP_RE.captures(class_text) {
        return Some(cap.get(1)?.as_str().to_owned());
    }
    if is_eloquent {
        let snake = to_snake_case(class_name);
        let plural = if snake.ends_with('s') {
            snake
        } else {
            format!("{snake}s")
        };
        return Some(plural);
    }
    None
}

fn to_snake_case(name: &str) -> String {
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

fn apply_php_special_calls(
    calls: &[CallSite<'_>],
    file_path: &str,
    project_name: &str,
    is_test: bool,
    pf: &mut ParsedFile,
) {
    if is_test {
        return;
    }
    for call in calls {
        // WordPress: register_rest_route('myplugin/v1', '/orders', ...)
        if call.method.eq_ignore_ascii_case("register_rest_route") {
            let ns = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .unwrap_or("");
            let path = call
                .args
                .get(1)
                .and_then(|a| a.string_value.as_deref())
                .unwrap_or("");
            if !ns.is_empty() || !path.is_empty() {
                let route = normalize_http_route(ns, path);
                let ep_id = ids::endpoint_id(project_name, "REQUEST", &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("REQUEST {route}"))
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_prop("http_method", json!("REQUEST"))
                        .with_prop("route", json!(route))
                        .with_prop("framework", json!("wordpress"))
                        .with_prop("line", json!(call.line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                ));
            }
        }
        // Laravel DB::table('orders') -> Table + ReadsFrom + Database
        if call.method.eq_ignore_ascii_case("table")
            && call.receiver.to_ascii_lowercase().contains("db")
            && let Some(tbl) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty() && s.len() <= 80)
            {
                let tid = ids::table_id(tbl);
                pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, tbl)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("sql"),
                );
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &tid,
                    RelationshipKind::ReadsFrom,
                ));
            }
    }
}

fn build_php_extensions() -> ExtensionRegistry {
    ExtensionRegistry::new(vec![
        // 1. Laravel Routing, DB, Queue/Event, Http Client
        DeclarativeExtension {
            id: "laravel-router",
            name: "Laravel Router",
            supported_patterns: &["illuminate/support/facades/route", "illuminate/routing*"],
            is_built_in: true,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[HttpRouteRule {
                methods: &["get", "post", "put", "delete", "patch", "options", "any"],
                receiver_hints: &["route", "router"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "laravel-db",
            name: "Laravel DB",
            supported_patterns: &["illuminate/support/facades/db", "illuminate/database*"],
            is_built_in: true,
            data_store_rules: &[DataStoreRule {
                methods: &["table", "select", "insert", "update", "delete", "statement"],
                receiver_hints: &["db"],
                db_engine: "sql",
                static_target: Some("laravel-db"),
                is_write_methods: &["insert", "update", "delete", "statement"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[SqlSinkRule {
                methods: &["select", "insert", "update", "delete", "statement", "raw"],
                receiver_hints: &["db"],
                db_engine: "sql",
                require_sql_text: true,
            }],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "laravel-queue-event",
            name: "Laravel Queue & Events",
            supported_patterns: &[
                "illuminate/support/facades/queue",
                "illuminate/support/facades/event",
                "illuminate/support/facades/bus",
            ],
            is_built_in: true,
            data_store_rules: &[],
            messaging_rules: &[MessagingRule {
                broker: "laravel-queue",
                publish_methods: &["push", "later", "dispatch", "dispatchSync", "broadcast"],
                subscribe_methods: &["listen", "subscribe"],
                receiver_hints: &["queue", "event", "bus"],
                topic_arg_index: 0,
                static_topic: Some("laravel-jobs"),
            }],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        // 2. WordPress Hooks
        DeclarativeExtension {
            id: "wordpress-hooks",
            name: "WordPress Hooks",
            supported_patterns: &[],
            is_built_in: true,
            data_store_rules: &[],
            messaging_rules: &[MessagingRule {
                broker: "wordpress-hooks",
                publish_methods: &["do_action", "apply_filters"],
                subscribe_methods: &["add_action", "add_filter"],
                receiver_hints: &[],
                topic_arg_index: 0,
                static_topic: None,
            }],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        // 3. PDO & mysqli
        DeclarativeExtension {
            id: "php-pdo-mysqli",
            name: "PDO / mysqli",
            supported_patterns: &["pdo", "mysqli"],
            is_built_in: true,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[SqlSinkRule {
                methods: &[
                    "query",
                    "prepare",
                    "exec",
                    "real_query",
                    "mysqli_query",
                    "mysql_query",
                    "executeQuery",
                    "executeStatement",
                ],
                receiver_hints: &[],
                db_engine: "sql",
                require_sql_text: true,
            }],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        // 4. Guzzle / Laravel Http client
        DeclarativeExtension {
            id: "php-http-client",
            name: "Guzzle / Laravel Http",
            supported_patterns: &["guzzlehttp*", "illuminate/support/facades/http"],
            is_built_in: true,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[
                OutboundHttpRule {
                    methods: &["get", "post", "put", "delete", "patch", "head", "send"],
                    receiver_hints: &["http", "guzzle", "client"],
                    url_arg_index: 0,
                    service_label: "http-client",
                },
                OutboundHttpRule {
                    methods: &["request", "requestAsync"],
                    receiver_hints: &["guzzle", "client", "http"],
                    url_arg_index: 1,
                    service_label: "guzzle",
                },
            ],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        // 5. Predis / PhpRedis
        DeclarativeExtension {
            id: "php-redis",
            name: "Predis / PhpRedis",
            supported_patterns: &["predis*", "redis", "illuminate/support/facades/redis"],
            is_built_in: true,
            data_store_rules: &[DataStoreRule {
                methods: &[
                    "get", "set", "del", "hget", "hset", "lpush", "rpush", "sadd", "expire", "incr",
                    "decr",
                ],
                receiver_hints: &["redis", "predis", "cache"],
                db_engine: "redis",
                static_target: Some("redis"),
                is_write_methods: &["set", "del", "hset", "lpush", "rpush", "sadd", "expire", "incr", "decr"],
                emit_query: true,
                emit_dataset: false,
            }],
            messaging_rules: &[MessagingRule {
                broker: "redis-pubsub",
                publish_methods: &["publish"],
                subscribe_methods: &["subscribe", "psubscribe"],
                receiver_hints: &["redis", "predis"],
                topic_arg_index: 0,
                static_topic: None,
            }],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
    ])
}

fn extract_php_inheritance(
    node: Node<'_>,
    type_id: &str,
    src: &str,
    pf: &mut ParsedFile,
    base_classes: &mut Vec<String>,
) {
    let k = kinds();
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let cid = child.kind_id();
        if cid == k.base_clause {
            let (line, _) = line_range(child);
            let text = node_text_trimmed(child, src);
            let rest = text
                .strip_prefix("extends")
                .map(str::trim)
                .unwrap_or(text);
            for base in rest.split(',') {
                let b = base.trim().trim_start_matches('\\');
                if !b.is_empty() {
                    base_classes.push(b.to_owned());
                    pf.add_unresolved(
                        UnresolvedRef::new(type_id, b, RelationshipKind::InheritsFrom)
                            .with_line(line),
                    );
                }
            }
        } else if cid == k.class_interface_clause {
            let (line, _) = line_range(child);
            let text = node_text_trimmed(child, src);
            let rest = text
                .strip_prefix("implements")
                .map(str::trim)
                .unwrap_or(text);
            for iface in rest.split(',') {
                let i = iface.trim().trim_start_matches('\\');
                if !i.is_empty() {
                    pf.add_unresolved(
                        UnresolvedRef::new(type_id, i, RelationshipKind::Implements)
                            .with_line(line),
                    );
                }
            }
        }
    }
}

fn qualify_php_name(ns: Option<&str>, name: &str) -> String {
    match ns {
        Some(n) if !n.is_empty() => {
            let mut s = String::with_capacity(n.len() + 1 + name.len());
            s.push_str(n);
            s.push('\\');
            s.push_str(name);
            s
        }
        _ => name.to_string(),
    }
}

mod kinds;
mod uast;
#[cfg(test)]
mod tests;

use kinds::kinds;
