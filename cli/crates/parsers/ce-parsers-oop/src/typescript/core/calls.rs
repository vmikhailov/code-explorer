use super::*;

impl<'a, 'b> TsWalker<'a, 'b> {
    /// Single-pass recursive body walker that extracts:
    /// - Control-flow `Scope` nodes (`try`, `catch`, `finally`, `branch`, `loop`, `switch`)
    /// - Nested `Function`s (function declarations, assigned arrow/function exprs, named callbacks,
    ///   object literal methods) and nested `Class`es
    /// - `CallSite`s, `CallLiteral`s, `CallArgument`s, `UnresolvedRef(Calls/Instantiates/Triggers)`,
    ///   and Express/Fastify/Hono/Koa routes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn walk_body(
        &mut self,
        node: Node<'_>,
        enclosing_id: &str,
        depth: u32,
        loop_depth: u32,
        seen_local_calls: &mut FxHashSet<&'a str>,
        is_top_level: bool,
        mut sink_arg_idents: Option<&mut FxHashSet<&'a str>>,
    ) {
        let src = self.ctx.source;
        let k = self.k;
        let nid = node.kind_id();
        if nid == 0 {
            return;
        }
        if nid == k.class_declaration
            || nid == k.abstract_class_declaration
            || nid == k.class_expr
        {
            self.handle_class(node, enclosing_id, false, &[]);
            return;
        } else if nid == k.interface_declaration {
            self.handle_interface(node, enclosing_id, false);
            return;
        } else if nid == k.type_alias_declaration {
            self.handle_type_alias(node, enclosing_id, false);
            return;
        } else if nid == k.enum_declaration {
            self.handle_enum(node, enclosing_id, false);
            return;
        } else if nid == k.function_declaration || nid == k.generator_function_declaration {
            self.handle_function(node, enclosing_id, None, false, "function");
            return;
        } else if nid == k.arrow_function {
            // Anonymous callback arrow function: walk into its body preserving `is_top_level`
            // so callbacks inside a function emit Scope nodes under `enclosing_id`
            // (matching C# Layer3ScopeTreeEnricher.WalkSyntaxSubtree which only skips FunctionDeclSyntax/TypeDeclSyntax).
            self.walk_children(
                node,
                enclosing_id,
                depth,
                loop_depth,
                seen_local_calls,
                is_top_level,
                sink_arg_idents,
            );
            return;
        } else if nid == k.function_expression || nid == k.generator_function {
            // Named function expression (e.g. `setTimeout(function tick() { ... })`)
            if let Some(name) = child_by_field_text(node, "name", src)
                && !name.is_empty()
            {
                self.handle_function(node, enclosing_id, Some(("", name)), false, "function");
                return;
            }
            // Unnamed function expression: walk its body preserving `is_top_level`
            self.walk_children(
                node,
                enclosing_id,
                depth,
                loop_depth,
                seen_local_calls,
                is_top_level,
                sink_arg_idents,
            );
            return;
        } else if nid == k.variable_declarator {
            if let Some(name) = child_by_field_text(node, "name", src) {
                if is_simple_identifier(name)
                    && let Some(ty) = extract_type_annotation_text(node, src, k).or_else(|| {
                        node.child_by_field_name("value")
                            .and_then(|v| infer_ts_initializer_type(v, src, k))
                    })
                {
                    self.pf.add_var_binding(name, ty);
                }
                let is_const_decl = node.parent().is_some_and(|p| {
                    p.kind_id() == k.lexical_declaration && has_child_keyword(p, "const", src)
                });
                let in_loop_header = node
                    .parent()
                    .and_then(|p| p.parent())
                    .is_some_and(|gp| {
                        let gpid = gp.kind_id();
                        gpid == k.for_statement || gpid == k.for_in_statement
                    });
                let init_text = node
                    .child_by_field_name("value")
                    .map(|v| node_text_trimmed(v, src))
                    .unwrap_or("");
                let (decl_start_line, _) = line_range(node);
                if is_simple_identifier(name) {
                    if let Some(expr) =
                        extract_ts_foldable_expr(node.child_by_field_name("value"), src, k)
                    {
                        self.const_list
                            .push(serde_json::json!([name, decl_start_line, expr]));
                    } else if !is_top_level {
                        let marker = if init_text.contains(".get(") {
                            "$call_origin:get"
                        } else {
                            ""
                        };
                        self.const_list
                            .push(serde_json::json!([name, decl_start_line, marker]));
                    }
                }
                if !in_loop_header
                    && !name.is_empty()
                    && (is_const_decl || is_config_or_etl_variable(name, init_text))
                    && self
                        .seen_member_names_by_parent
                        .insert((enclosing_id.to_owned(), name.to_owned()))
                {
                    let (start_line, end_line) = line_range(node);
                    let mem_id = self.alloc_member_id(name, start_line);
                    let bounded_init = ce_parsers_shared::bounded_initializer_text(init_text, 512);
                    let var_type = ce_parsers_shared::classify_raw_variable(
                        name, &bounded_init, "local", is_const_decl,
                    )
                    .unwrap_or_else(|| "variable".to_owned());
                    let mut mnode = ExtractedNode::new(&mem_id, NodeKind::Member, name)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_language(self.lang_label)
                        .with_symbol(name)
                        .with_line_range(start_line, end_line)
                        .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
                        .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
                        .with_prop("line_start", start_line)
                        .with_prop("line_end", end_line)
                        .with_prop("loc", end_line.saturating_sub(start_line).saturating_add(1))
                        .with_prop("member_kind", "variable")
                        .with_prop("variable_type", var_type)
                        .with_prop("initializer_expression", bounded_init)
                        .with_prop("is_constant", is_const_decl);
                    if let Some(sv) = extract_ts_const_string(node.child_by_field_name("value"), src, k) {
                        mnode = mnode.with_prop("value", sv);
                    } else if is_const_decl
                        && let Some(host_url) =
                            extract_host_builder_url(name, node.child_by_field_name("value"), src, k)
                    {
                        mnode = mnode.with_prop("value", host_url);
                    }
                    self.pf.add_node(mnode);
                    self.pf.add_edge(ExtractedEdge::new(
                        enclosing_id,
                        &mem_id,
                        RelationshipKind::Contains,
                    ));
                }

                if is_simple_identifier(name)
                    && let Some(val) = node.child_by_field_name("value")
                {
                    let unwrapped = unwrap_ts_expr(val, k);
                    if let Some(fn_node) = unwrap_function_value(unwrapped, src, k) {
                        self.handle_function(
                            fn_node,
                            enclosing_id,
                            Some(("", name)),
                            false,
                            "function",
                        );
                        if unwrapped.kind_id() == k.call_expression {
                            let is_iife = unwrapped
                                .child_by_field_name("function")
                                .map(|f| unwrap_ts_expr(f, k))
                                .is_some_and(|f| f.id() == fn_node.id());
                            if is_iife {
                                self.emit_call_arguments_and_literals(
                                    unwrapped,
                                    enclosing_id,
                                    name,
                                    false,
                                    sink_arg_idents.as_deref_mut(),
                                );
                                if let Some(args) = unwrapped.child_by_field_name("arguments") {
                                    self.walk_body(
                                        args,
                                        enclosing_id,
                                        depth,
                                        loop_depth,
                                        seen_local_calls,
                                        is_top_level,
                                        sink_arg_idents,
                                    );
                                }
                            } else {
                                self.record_call_expression(
                                    unwrapped,
                                    enclosing_id,
                                    is_top_level,
                                    Some(seen_local_calls),
                                    sink_arg_idents.as_deref_mut(),
                                );
                            }
                        }
                        return;
                    } else if unwrapped.kind_id() == k.class_expr {
                        self.handle_class_named(unwrapped, enclosing_id, false, &[], Some(name));
                        return;
                    } else if unwrapped.kind_id() == k.object {
                        self.extract_object_literal_members(unwrapped, enclosing_id, name, false, 0);
                        return;
                    }
                }
            }
        } else if nid == k.assignment_expression {
            if let Some(left) = node.child_by_field_name("left")
                && let Some(right) = node.child_by_field_name("right")
            {
                let lhs = node_text_trimmed(left, src);
                let (assign_line, _) = line_range(node);
                if let Some(field_name) = lhs.strip_prefix("this.")
                    && is_simple_identifier(field_name)
                    && let Some(expr) = extract_ts_foldable_expr(Some(right), src, k)
                {
                    self.const_list
                        .push(serde_json::json!([lhs, assign_line, expr]));
                }
                let unwrapped = unwrap_ts_expr(right, k);
                if k.is_function_expr(unwrapped.kind_id()) {
                    let (owner, short) = split_qualified_name(lhs);
                    if !short.is_empty() && short.len() <= 80 {
                        self.handle_function(
                            unwrapped,
                            enclosing_id,
                            Some((owner, short)),
                            false,
                            "function",
                        );
                        return;
                    }
                } else if unwrapped.kind_id() == k.class_expr {
                    let lhs = node_text_trimmed(left, src);
                    let (_, short) = split_qualified_name(lhs);
                    let fallback = if short.is_empty() { lhs } else { short };
                    self.handle_class_named(unwrapped, enclosing_id, false, &[], Some(fallback));
                    return;
                }
            }
        } else if nid == k.pair {
            if let Some(raw_key) = child_by_field_text(node, "key", src)
                && let Some(val) = node.child_by_field_name("value")
            {
                let key = strip_quotes(raw_key);
                let unwrapped = unwrap_ts_expr(val, k);
                if !key.is_empty() && key.len() <= 80 && k.is_function_expr(unwrapped.kind_id()) {
                    self.handle_function(
                        unwrapped,
                        enclosing_id,
                        Some(("", key)),
                        false,
                        "method",
                    );
                    return;
                } else if unwrapped.kind_id() == k.class_expr {
                    self.handle_class(unwrapped, enclosing_id, false, &[]);
                    return;
                }
            }
        } else if nid == k.method_definition {
            self.handle_method(node, enclosing_id, "", None);
            return;
        } else if nid == k.call_expression {
            if let Some(jest_fn_id) = self.record_call_expression(
                node,
                enclosing_id,
                is_top_level,
                Some(seen_local_calls),
                sink_arg_idents.as_deref_mut(),
            ) {
                self.walk_children(
                    node,
                    &jest_fn_id,
                    depth,
                    loop_depth,
                    seen_local_calls,
                    is_top_level,
                    sink_arg_idents,
                );
                return;
            }
        } else if nid == k.new_expression {
            self.record_new_expression(node, enclosing_id);
        } else if nid == k.jsx_opening_element || nid == k.jsx_self_closing_element {
            if let Some(name_node) = node.child_by_field_name("name") {
                let tag = node_text_trimmed(name_node, src);
                if !tag.is_empty() && tag.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
                {
                    let (line, _) = start_position_1based(node);
                    let is_new = if is_top_level {
                        self.top_level_calls.insert(tag)
                    } else {
                        seen_local_calls.insert(tag)
                    };
                    if is_new {
                        self.pf.add_unresolved(
                            UnresolvedRef::new(enclosing_id, tag, RelationshipKind::Calls)
                                .with_line(line),
                        );
                    }
                }
            }
        } else if nid == k.string || nid == k.template_string {
            let raw = node_text(node, src);
            if !self.is_test
                && (raw.contains("CALL ") || raw.contains("call "))
                && !raw.contains("${")
            {
                let normalized = raw.replace("\\`", "`");
                for proc_name in ce_parsers_shared::extract_sql_called_procedures(&normalized) {
                    let pid = format!("ws:proc:{}", proc_name.to_ascii_lowercase());
                    self.pf.add_node(
                        ExtractedNode::new(&pid, NodeKind::Procedure, &proc_name)
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path),
                    );
                    self.pf.add_edge(ExtractedEdge::new(
                        enclosing_id,
                        &pid,
                        RelationshipKind::Calls,
                    ));
                }
            } else if raw.len() >= 8
                && !node
                    .parent()
                    .and_then(|p| p.parent())
                    .is_some_and(|gp| gp.kind_id() == k.call_expression)
            {
                let unquoted = strip_quotes(raw);
                if ce_parsers_shared::looks_like_sql(unquoted) {
                    let (line, _) = start_position_1based(node);
                    let q_name = ce_parsers_shared::classify_sql_query_name(unquoted);
                    let q_id = ids::query_id(self.ctx.file_path, q_name);
                    if !self.pf.nodes.iter().any(|n| n.id == q_id) {
                        let mut qn = ExtractedNode::new(&q_id, NodeKind::Query, q_name)
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path)
                            .with_prop("raw_sql", unquoted)
                            .with_prop("line", line)
                            .with_prop("start_line", line)
                            .with_prop("is_standalone_sql", true);
                        if self.is_test {
                            qn = qn.with_prop("is_test", true);
                        }
                        self.pf.add_node(qn);
                    }
                    self.pf.add_edge(ExtractedEdge::new(
                        enclosing_id,
                        &q_id,
                        RelationshipKind::QueriesDb,
                    ));
                }
            }
        }

        self.walk_children(
            node,
            enclosing_id,
            depth,
            loop_depth,
            seen_local_calls,
            is_top_level,
            sink_arg_idents,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn walk_children(
        &mut self,
        node: Node<'_>,
        enclosing_id: &str,
        depth: u32,
        loop_depth: u32,
        seen_local_calls: &mut FxHashSet<&'a str>,
        is_top_level: bool,
        mut sink_arg_idents: Option<&mut FxHashSet<&'a str>>,
    ) {
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let child = cursor.node();
            if child.is_named() {
                self.walk_body(
                    child,
                    enclosing_id,
                    depth,
                    loop_depth,
                    seen_local_calls,
                    is_top_level,
                    sink_arg_idents.as_deref_mut(),
                );
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn record_call_expression(
        &mut self,
        call_node: Node<'_>,
        enclosing_id: &str,
        is_top_level: bool,
        seen_local_calls: Option<&mut FxHashSet<&'a str>>,
        sink_arg_idents: Option<&mut FxHashSet<&'a str>>,
    ) -> Option<String> {
        let src = self.ctx.source;
        let k = self.k;
        let fn_node = call_node.child_by_field_name("function")?;

        // Handle curried Jest/Vitest `it.each(...)('title', fn)` / `test.each(...)('title', fn)` / `describe.each(...)('title', fn)`
        if self.is_test && fn_node.kind_id() == k.call_expression
            && let Some(inner_fn) = fn_node.child_by_field_name("function") {
                let (inner_recv, inner_callee) = extract_ts_callee(inner_fn, src, k);
                if inner_callee == "each"
                    && let Some(r) = inner_recv
                    && matches!(
                        r,
                        "describe"
                            | "it"
                            | "test"
                            | "describe.only"
                            | "describe.skip"
                            | "it.only"
                            | "it.skip"
                            | "test.only"
                            | "test.skip"
                    )
                {
                    let is_suite = r.starts_with("describe");
                    let is_pw = self.imports.iter().any(|i| i.contains("playwright"));
                    let title = first_ts_string_arg(call_node, src, k).unwrap_or("unnamed");
                    let prefix = match (is_pw, is_suite) {
                        (true, true) => "Playwright:Suite:",
                        (true, false) => "Playwright:Test:",
                        (false, true) => "Jest:Suite:",
                        (false, false) => "Jest:Test:",
                    };
                    let fn_name = format!("{prefix}{title}");
                    let (start_line, end_line) = line_range(call_node);
                    let fn_id = self.alloc_fn_id(&fn_name);
                    let extracted = ExtractedNode::new(&fn_id, NodeKind::Function, &fn_name)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_language(self.lang_label)
                        .with_symbol(&fn_name)
                        .with_line_range(start_line, end_line)
                        .with_prop("line_start", start_line)
                        .with_prop("line_end", end_line)
                        .with_prop("is_test", true);
                    self.pf.add_node(extracted);
                    self.pf.add_edge(ExtractedEdge::new(
                        enclosing_id,
                        &fn_id,
                        RelationshipKind::Contains,
                    ));
                    if enclosing_id != self.file_id {
                        self.pf.add_edge(ExtractedEdge::new(
                            enclosing_id,
                            &fn_id,
                            RelationshipKind::Calls,
                        ));
                    }
                    return Some(fn_id);
                }
            }

        let (receiver, callee) = extract_ts_callee(fn_node, src, k);
        if callee.is_empty() {
            return None;
        }

        let (line, col) = start_position_1based(call_node);
        let full_callee = node_text_trimmed(unwrap_ts_callee_expr(fn_node, k), src);

        // CommonJS require(...)
        if callee == "require" && receiver.is_none() {
            if let Some(spec) = first_ts_string_arg(call_node, src, k)
                && !spec.is_empty()
            {
                self.record_import(spec);
                self.pf.add_unresolved(
                    UnresolvedRef::new(&self.file_id, spec, RelationshipKind::DependsOn)
                        .with_line(line)
                        .with_prop("import_kind", "require"),
                );
            }
            return None;
        }

        // Collect CallSite for semantic libraries & framework extensions
        let site_args = extract_call_args(call_node, src, MAX_CALL_SITE_ARGS, k);
        self.calls.push(CallSite {
            receiver: receiver.unwrap_or(""),
            method: callee,
            full_callee,
            args: site_args,
            line,
            col,
            enclosing_id: enclosing_id.to_owned(),
        });

        // Emit CallLiteral & sink-scoped CallArgument nodes for arguments
        self.emit_call_arguments_and_literals(
            call_node,
            enclosing_id,
            full_callee,
            false,
            sink_arg_idents,
        );

        // Jest / Vitest / Mocha `describe('...', fn)` and `it('...', fn)` / `test('...', fn)`
        // materialize synthetic test Function nodes (`Jest:Suite:<title>` / `Jest:Test:<title>`),
        // falling back to `"unnamed"` when the first argument is a template literal or identifier,
        // matching C# `TypeScriptFileVisitor`.
        let mut jest_fn_id: Option<String> = None;
        if self.is_test
            && matches!(
                callee,
                "describe" | "it" | "test" | "fdescribe" | "fit" | "xdescribe" | "xit" | "only" | "skip" | "concurrent"
            )
            && (receiver.is_none()
                || receiver.is_some_and(|r| matches!(r, "describe" | "it" | "test")))
            && (matches!(callee, "describe" | "it" | "test" | "fdescribe" | "fit" | "xdescribe" | "xit")
                || receiver.is_some())
            && call_node
                .child_by_field_name("arguments")
                .is_some_and(|a| a.named_child_count() >= 2)
        {
            let title = first_ts_string_arg(call_node, src, k)
                .filter(|t| !t.is_empty())
                .unwrap_or("unnamed");
            let is_suite = matches!(callee, "describe" | "fdescribe" | "xdescribe")
                || receiver == Some("describe");
            let is_pw = self.imports.iter().any(|i| i.contains("playwright"));
            let prefix = match (is_pw, is_suite) {
                (true, true) => "Playwright:Suite:",
                (true, false) => "Playwright:Test:",
                (false, true) => "Jest:Suite:",
                (false, false) => "Jest:Test:",
            };
            let fn_name = format!("{prefix}{title}");
            let (start_line, end_line) = line_range(call_node);
            let fn_id = self.alloc_fn_id(&fn_name);
            let extracted = ExtractedNode::new(&fn_id, NodeKind::Function, &fn_name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language(self.lang_label)
                .with_symbol(&fn_name)
                .with_line_range(start_line, end_line)
                .with_prop("line_start", start_line)
                .with_prop("line_end", end_line)
                .with_prop("is_test", true);
            self.pf.add_node(extracted);
            self.pf.add_edge(ExtractedEdge::new(
                enclosing_id,
                &fn_id,
                RelationshipKind::Contains,
            ));
            if enclosing_id != self.file_id {
                self.pf.add_edge(ExtractedEdge::new(
                    enclosing_id,
                    &fn_id,
                    RelationshipKind::Calls,
                ));
            }
            jest_fn_id = Some(fn_id);
        }

        // Express / Fastify / Hono / Koa route registration:
        // e.g. `app.get("/api/users", listUsers)`, `router.post(ROUTES.ITEMS, handler)`
        // Require a router/server receiver and non-test file so HTTP client calls
        // (`request.post("/api/...")`, `axios.get(...)`, Playwright `apiRequest.get(...)`)
        // are never misclassified as server endpoints.
        if !self.is_test
            && let Some(recv) = receiver
            && is_router_receiver(recv)
            && let Some(http_method) = http_route_method(callee)
        {
            let route_opt = first_ts_string_arg(call_node, src, k).or_else(|| {
                if is_router_receiver(recv) {
                    call_node
                        .child_by_field_name("arguments")
                        .and_then(|a| a.named_child(0))
                        .map(|n| node_text_trimmed(n, src))
                        .filter(|s| {
                            let upper = s.to_ascii_uppercase();
                            !s.is_empty()
                                && s.len() <= 120
                                && !s.starts_with('{')
                                && !s.starts_with('(')
                                && !s.contains("=>")
                                && (upper.contains("ROUTE")
                                    || upper.contains("PATH")
                                    || upper.contains("ENDPOINT"))
                        })
                } else {
                    None
                }
            });
            if let Some(route) = route_opt
                && (route.starts_with('/')
                    || (is_router_receiver(recv)
                        && (route.to_ascii_uppercase().contains("ROUTE")
                            || route.to_ascii_uppercase().contains("PATH")
                            || route.to_ascii_uppercase().contains("ENDPOINT"))))
            {
                let fw = infer_js_web_framework(recv);
                let ep_id = self.emit_endpoint(enclosing_id, None, http_method, route, line, fw);
                for handler in extract_route_handlers(call_node, src, k) {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&ep_id, handler, RelationshipKind::Triggers)
                            .with_line(line),
                    );
                }
            }
        }

        // Standard CALLS reference (deduplicated per scope).
        // Match C# `TypeScriptFileVisitor.FindCallName` (`tree-sitter-typescript 0.21`):
        // `await expr<T>(args)` (`instantiation_expression` or `await_expression > call_expression[type_arguments]`)
        // does not emit a method `CALLS` reference.
        let is_awaited_generic_call = call_node
            .parent()
            .is_some_and(|p| p.kind_id() == k.await_expression)
            && call_node.child_by_field_name("type_arguments").is_some();
        if fn_node.kind_id() != k.instantiation_expression && !is_awaited_generic_call {
            let is_new = if is_top_level {
                self.top_level_calls.insert(callee)
            } else if let Some(seen) = seen_local_calls {
                seen.insert(callee)
            } else {
                true
            };
            if is_new {
                let mut uref = UnresolvedRef::new(enclosing_id, callee, RelationshipKind::Calls)
                    .with_line(line);
                if let Some(r) = receiver {
                    uref = uref.with_qualifier(r);
                }
                self.pf.add_unresolved(uref);
            }
        }

        // Callback identifier arguments (`TypeScriptImportAndCallbackHelper.CollectCallbackArgumentReferences`)
        if let Some(args_node) = call_node.child_by_field_name("arguments") {
            let mut ac = args_node.walk();
            if ac.goto_first_child() {
                loop {
                    let arg = ac.node();
                    if arg.kind_id() == k.identifier {
                        let cb_name = node_text_trimmed(arg, src);
                        if !cb_name.is_empty() && !is_ignored_callback_identifier(cb_name) {
                            let (aline, _) = start_position_1based(arg);
                            self.pf.add_unresolved(
                                UnresolvedRef::new(enclosing_id, cb_name, RelationshipKind::Calls)
                                    .with_line(aline)
                                    .with_prop("arg_flow", "callback_arg"),
                            );
                        }
                    }
                    if !ac.goto_next_sibling() {
                        break;
                    }
                }
            }
        }

        jest_fn_id
    }

    pub(super) fn record_new_expression(&mut self, new_node: Node<'_>, enclosing_id: &str) {
        let src = self.ctx.source;
        let Some(ctor_node) = new_node.child_by_field_name("constructor") else {
            return;
        };
        let full_ctor = node_text_trimmed(ctor_node, src);
        let clean_ctor = strip_generic_args(full_ctor);
        if clean_ctor.is_empty() {
            return;
        }
        let (line, col) = start_position_1based(new_node);

        self.pf.add_unresolved(
            UnresolvedRef::new(enclosing_id, clean_ctor, RelationshipKind::Instantiates)
                .with_line(line),
        );
        self.pf.add_unresolved(
            UnresolvedRef::new(enclosing_id, clean_ctor, RelationshipKind::Calls)
                .with_line(line)
                .with_prop("is_ctor", true),
        );

        let k = self.k;
        let (receiver, method) = extract_ts_callee(ctor_node, src, k);
        let method_name = if method.is_empty() { clean_ctor } else { method };
        let site_args = extract_call_args(new_node, src, MAX_CALL_SITE_ARGS, k);
        self.calls.push(CallSite {
            receiver: receiver.unwrap_or(""),
            method: method_name,
            full_callee: full_ctor,
            args: site_args,
            line,
            col,
            enclosing_id: enclosing_id.to_owned(),
        });

        self.emit_call_arguments_and_literals(new_node, enclosing_id, full_ctor, false, None);
    }

    pub(super) fn emit_call_arguments_and_literals(
        &mut self,
        call_node: Node<'_>,
        enclosing_id: &str,
        callee: &str,
        is_decorator: bool,
        mut sink_arg_idents: Option<&mut FxHashSet<&'a str>>,
    ) {
        if self.is_test {
            return;
        }
        let src = self.ctx.source;
        let k = self.k;
        let Some(args_node) = call_node.child_by_field_name("arguments") else {
            return;
        };
        let is_sink = !is_decorator && is_semantic_sink_call(callee);
        let callee_clean = callee.strip_prefix("this.").unwrap_or(callee);
        let mut cursor = args_node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let mut arg_index = 0usize;
        loop {
            let c = cursor.node();
            if c.is_named() {
                if is_sink
                    && let Some(idents) = sink_arg_idents.as_deref_mut()
                {
                    collect_referenced_identifiers(c, src, idents, k);
                }

                let (line, col) = start_position_1based(c);
                let cid = c.kind_id();
                if !self.is_test && !is_decorator {
                    let expr_text = node_text_trimmed(c, src);
                    let method_short = callee_clean.rsplit('.').next().unwrap_or(callee_clean);
                    self.pf.record_call_slice(
                        enclosing_id,
                        callee_clean,
                        method_short,
                        arg_index as u32,
                        expr_text,
                        line,
                        col,
                        self.is_test,
                    );
                }
                let _ = is_sink;
                if cid == k.string || cid == k.template_string {
                    let val = strip_quotes(node_text(c, src));
                    if !val.trim().is_empty()
                        && val.len() <= 4096
                        && (cid == k.string || !val.contains("${"))
                        && !ce_parsers_shared::looks_like_sql(val)
                    {
                        emit_call_literal_node(
                            self.pf,
                            self.ctx.file_path,
                            enclosing_id,
                            callee,
                            val,
                            false,
                            arg_index,
                            line,
                            col,
                            is_decorator,
                            self.is_test,
                        );
                    }
                } else if !is_decorator && cid == k.object {
                    let mut oc = c.walk();
                    if oc.goto_first_child() {
                        loop {
                            let prop = oc.node();
                            if prop.kind_id() == k.pair
                                && let Some(raw_key) = child_by_field_text(prop, "key", src)
                                && let Some(pval) = prop.child_by_field_name("value")
                            {
                                let key = strip_quotes(raw_key);
                                let (pline, pcol) = start_position_1based(pval);
                                if let Some(prop_nature) = self
                                    .pf
                                    .semantic_profile
                                    .resolve_object_property_nature(callee_clean, key)
                                    && !self.is_test
                                    && !self.in_arrow_fn
                                {
                                    let expr_text = node_text_trimmed(pval, src);
                                    if !expr_text.is_empty() && expr_text.len() <= 120 {
                                        let mut ref_param_idx: Option<usize> = None;
                                        for p in self.pf.fn_params.iter_mut().rev() {
                                            if p.fn_id != enclosing_id {
                                                break;
                                            }
                                            if !p.name.is_empty()
                                                && expr_text
                                                    .split(|ch: char| {
                                                        !ch.is_ascii_alphanumeric() && ch != '_'
                                                    })
                                                    .any(|tok| tok == p.name)
                                            {
                                                if ref_param_idx.is_none() {
                                                    ref_param_idx = Some(p.index);
                                                }
                                                if p.nature.is_none() {
                                                    p.nature = Some(prop_nature);
                                                    p.sink_callee = Some(callee_clean.to_owned());
                                                }
                                            }
                                        }
                                        self.pf.call_slices.push(ce_parsers_shared::CallSliceSignal {
                                            caller_id: enclosing_id.to_owned(),
                                            file_path: self.ctx.file_path.to_owned(),
                                            callee: callee_clean.to_owned(),
                                            method_name: key.to_owned(),
                                            arg_index,
                                            raw_expr: expr_text.to_owned(),
                                            referenced_param_index: ref_param_idx,
                                            line: pline,
                                            col: pcol,
                                            is_test: self.is_test,
                                            nature: Some(prop_nature),
                                        });
                                    }
                                }
                            }
                            if !oc.goto_next_sibling() {
                                break;
                            }
                        }
                    }
                }
                arg_index += 1;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn emit_parameters_for_fn(
        &mut self,
        fn_node: Node<'_>,
        fn_id: &str,
        fn_name: &str,
        sink_arg_idents: &FxHashSet<&'a str>,
    ) {
        if self.is_test || fn_name.is_empty() || fn_name == "default" {
            return;
        }
        let src = self.ctx.source;
        let k = self.k;

        // Skip single-parameter untyped arrow functions (`x => x + 1`) to avoid callback noise.
        if fn_node.child_by_field_name("parameter").is_some() {
            return;
        }

        let Some(params) = fn_node
            .child_by_field_name("parameters")
            .or_else(|| first_child_of_kind_id(fn_node, k.formal_parameters))
        else {
            return;
        };

        let mut cursor = params.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let mut index = 0usize;
        loop {
            let c = cursor.node();
            if let Some((pname, ptype)) = extract_ts_param_info(c, src, k) {
                for dec in collect_direct_decorators(c, k) {
                    self.record_decorator(dec, "", fn_id, pname, "", false, true);
                }
                if let Some(pt) = ptype
                    && !pt.is_empty()
                {
                    self.pf.add_var_binding(pname, pt);
                }
                if !self.is_test {
                    let (line, col) = start_position_1based(c);
                    self.pf.fn_params.push(ce_parsers_shared::FnParamSignal {
                        fn_id: fn_id.to_owned(),
                        file_path: self.ctx.file_path.to_owned(),
                        language: self.lang_label.to_owned(),
                        index,
                        name: pname.to_owned(),
                        data_type: ptype.unwrap_or("").to_owned(),
                        line,
                        is_test: self.is_test,
                        nature: None,
                        sink_callee: None,
                    });
                    if let Some(def_val) = c.child_by_field_name("value").or_else(|| {
                        (c.kind_id() == k.assignment_pattern)
                            .then(|| c.child_by_field_name("right"))
                            .flatten()
                    }) {
                        let def_txt = node_text_trimmed(def_val, src);
                        let short_fn = fn_name.rsplit('.').next().unwrap_or(fn_name);
                        if !def_txt.is_empty() && !short_fn.is_empty() {
                            self.pf.record_call_slice(
                                fn_id,
                                short_fn,
                                short_fn,
                                index as u32,
                                def_txt,
                                line,
                                col,
                                self.is_test,
                            );
                        }
                    }
                }
                let _ = sink_arg_idents;
                index += 1;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_decorator(
        &mut self,
        dec_node: Node<'_>,
        owner_id: &str,
        target_id: &str,
        target_name: &str,
        class_route_prefix: &str,
        is_type_level: bool,
        is_param: bool,
    ) {
        let src = self.ctx.source;
        let k = self.k;
        let (line, _) = start_position_1based(dec_node);

        let (dec_name, args, call_opt) = if let Some(call) =
            first_child_of_kind_id(dec_node, k.call_expression)
        {
            let Some(func) = call.child_by_field_name("function") else {
                return;
            };
            let full = node_text_trimmed(func, src);
            let short = full.rsplit('.').next().unwrap_or(full);
            let args = extract_call_args(call, src, MAX_CALL_SITE_ARGS, k);
            (short, args, Some((call, full)))
        } else if let Some(ident) = first_child_of_kind_id(dec_node, k.identifier) {
            (node_text_trimmed(ident, src), Vec::new(), None)
        } else if let Some(mem) = first_child_of_kind_id(dec_node, k.member_expression) {
            let full = node_text_trimmed(mem, src);
            let short = full.rsplit('.').next().unwrap_or(full);
            (short, Vec::new(), None)
        } else {
            return;
        };

        if dec_name.is_empty() {
            return;
        }

        if let Some((call, full)) = call_opt {
            self.emit_call_arguments_and_literals(call, target_id, full, true, None);
            if is_type_level && !is_param && !target_id.is_empty() {
                self.pf.add_unresolved(
                    UnresolvedRef::new(target_id, dec_name, RelationshipKind::Calls).with_line(line),
                );
            }
        }

        if is_param {
            return;
        }

        self.decorators.push(DecoratorSite {
            name: dec_name,
            args,
            line,
            owner_id: owner_id.to_owned(),
            target_id: target_id.to_owned(),
            target_name: target_name.to_owned(),
            class_route_prefix: class_route_prefix.to_owned(),
            is_type_level,
        });
    }

    pub(super) fn emit_endpoint(
        &mut self,
        owner_id: &str,
        handler_fn_id: Option<&str>,
        http_method: &str,
        route: &str,
        line: u32,
        framework: &'static str,
    ) -> String {
        let ep_id = ids::endpoint_id(self.project_key, http_method, route);
        let mut ep_name = String::with_capacity(http_method.len() + 1 + route.len());
        ep_name.push_str(http_method);
        ep_name.push(':');
        ep_name.push_str(route);

        if self.seen_endpoint_ids.insert(ep_id.clone()) {
            let ep_node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_line_range(line, line)
                .with_prop("http_method", http_method)
                .with_prop("route", route)
                .with_prop("framework", framework);
            self.pf.add_node(ep_node);
        }

        self.pf
            .add_edge(ExtractedEdge::new(owner_id, &ep_id, RelationshipKind::Exposes));
        if let Some(fn_id) = handler_fn_id {
            self.pf
                .add_edge(ExtractedEdge::new(&ep_id, fn_id, RelationshipKind::Triggers));
        }
        ep_id
    }

    pub(super) fn alloc_type_id(&mut self, name: &str) -> String {
        let base = ids::type_id(self.ctx.file_path, name);
        let count = self.type_id_counts.entry(base.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            base
        } else {
            format!("{base}#{}", *count)
        }
    }

    pub(super) fn alloc_fn_id(&mut self, name: &str) -> String {
        let base = ids::function_id(self.ctx.file_path, name);
        let count = self.fn_id_counts.entry(base.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            base
        } else {
            format!("{base}#{}", *count)
        }
    }

    pub(super) fn alloc_member_id(&mut self, qualified_name: &str, start_line: u32) -> String {
        let base = ids::member_id(self.ctx.file_path, qualified_name);
        if self.seen_member_ids.insert(base.clone()) {
            base
        } else {
            let disambiguated = format!("{base}:{start_line}");
            self.seen_member_ids.insert(disambiguated.clone());
            disambiguated
        }
    }
}
