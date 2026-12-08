use super::*;

impl<'a, 'pf> PythonWalkState<'a, 'pf> {
    pub(super) fn push_python_decorator_site(
        &mut self,
        decorator: Node<'_>,
        owner_id: &str,
        target_id: &str,
        target_name: &str,
        is_type_level: bool,
    ) {
        let src = self.ctx.source;
        let k = kinds();
        let dec_raw = node_text_trimmed(decorator, src).trim_start_matches('@');
        let (line, _) = line_range(decorator);
        let (callee, args_opt) = if let Some(call) = first_child_of_kind_id(decorator, k.call) {
            let callee = call
                .child_by_field_name("function")
                .map(|f| node_text_trimmed(f, src))
                .unwrap_or("");
            (callee, call.child_by_field_name("arguments"))
        } else {
            (dec_raw, None)
        };
        if callee.is_empty() {
            return;
        }
        let short_callee = callee.rsplit('.').next().unwrap_or(callee);
        let mut args = Vec::new();
        if let Some(args_node) = args_opt {
            let mut cursor = args_node.walk();
            if cursor.goto_first_child() {
                let mut arg_idx = 0usize;
                loop {
                    let child = cursor.node();
                    let cid = child.kind_id();
                    if cid == k.keyword_argument {
                        let raw = node_text_trimmed(child, src);
                        let val_node = child.child_by_field_name("value");
                        let string_value = val_node
                            .filter(|v| v.kind_id() == k.string)
                            .and_then(|v| {
                                let vr = node_text_trimmed(v, src);
                                let unq = unquote_python_string(vr).map(str::to_owned);
                                if !is_python_fstring(v, vr)
                                    && let Some(ref s) = unq
                                    && !s.trim().is_empty()
                                {
                                    let (lit_line, lit_col) = start_position_1based(v);
                                    emit_call_literal_node(
                                        self.pf,
                                        self.ctx.file_path,
                                        owner_id,
                                        short_callee,
                                        s,
                                        false,
                                        arg_idx,
                                        lit_line,
                                        lit_col,
                                        true,
                                        self.is_test,
                                    );
                                }
                                unq
                            });
                        args.push(CallArg {
                            raw,
                            string_value,
                            is_numeric: false,
                        });
                        arg_idx += 1;
                    } else if child.is_named() {
                        let raw = node_text_trimmed(child, src);
                        let string_value = if cid == k.string {
                            let unq = unquote_python_string(raw).map(str::to_owned);
                            if !is_python_fstring(child, raw)
                                && let Some(ref s) = unq
                                && !s.trim().is_empty()
                            {
                                let (lit_line, lit_col) = start_position_1based(child);
                                emit_call_literal_node(
                                    self.pf,
                                    self.ctx.file_path,
                                    owner_id,
                                    short_callee,
                                    s,
                                    false,
                                    arg_idx,
                                    lit_line,
                                    lit_col,
                                    true,
                                    self.is_test,
                                );
                            }
                            unq
                        } else {
                            None
                        };
                        args.push(CallArg {
                            raw,
                            string_value,
                            is_numeric: false,
                        });
                        arg_idx += 1;
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
        self.semantics.decorators.push(DecoratorSite {
            name: callee,
            args,
            line,
            owner_id: owner_id.to_owned(),
            target_id: target_id.to_owned(),
            target_name: target_name.to_owned(),
            class_route_prefix: String::new(),
            is_type_level,
        });
    }

    pub(super) fn visit_function(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        enclosing_fn: Option<&str>,
        decorators: &[Node<'_>],
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let start_col = (node.start_position().column as u32).saturating_add(1);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let qualified = join_qualified(enclosing_type, name);
        let id = self.unique_id(ids::function_id(self.ctx.file_path, name), start_line);
        let body_opt = node.child_by_field_name("body");
        let mut uast_scope_res = body_opt.map(|body| {
            self.uast_arena.clear();
            let uast_root = uast::convert_python_body_to_uast(&mut self.uast_arena, body, src);
            ce_uast::enricher::analyze_function_body_scopes(&self.uast_arena, uast_root, src)
        });
        let cc = uast_scope_res
            .as_ref()
            .map(|r| r.metrics.cyclomatic_complexity)
            .unwrap_or(1);
        let is_async = node_text(node, src).trim_start().starts_with("async ");

        let is_nested_fn = parent_id.contains(":Function:") || enclosing_fn.is_some();
        let vis = if is_nested_fn {
            "private"
        } else {
            python_visibility(name)
        };
        let file_name_lower = self.ctx.file_name().to_ascii_lowercase();
        let has_pytest_dep = self.ctx.project_packages.iter().any(|p| {
            let pl = p.to_ascii_lowercase();
            pl == "pytest" || pl.starts_with("pytest-") || pl.starts_with("pytest_")
        });
        let is_pytest_fn = has_pytest_dep
            && (file_name_lower.starts_with("test_")
                || file_name_lower.ends_with("_test.py")
                || name.starts_with("test_"));

        let mut extracted = ExtractedNode::new(&id, NodeKind::Function, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("python")
            .with_symbol(&qualified)
            .with_visibility(vis)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", start_col)
            .with_prop("end_col", end_col)
            .with_complexity(cc)
            .with_prop("is_method", enclosing_type.is_some())
            .with_prop("is_test", self.is_test || is_pytest_fn);
        if is_pytest_fn {
            extracted.set_prop("test_framework", "pytest");
        }
        if let Some(ref scope_res) = uast_scope_res {
            ce_parsers_shared::apply_uast_scope_metrics(&mut extracted, &scope_res.metrics);
        }

        if is_async {
            extracted.set_prop("is_async", true);
        }

        let params_node = node.child_by_field_name("parameters");
        if let Some(params) = params_node {
            let param_count = count_python_params(params);
            extracted.set_prop("parameter_count", param_count);
        }

        if let Some(ret) = node.child_by_field_name("return_type") {
            let rt = node_text_trimmed(ret, src);
            if !rt.is_empty() {
                extracted.set_prop("return_type", rt);
            }
        }

        if !decorators.is_empty() {
            let mut dec_names: Vec<&str> = Vec::with_capacity(decorators.len());
            for d in decorators {
                let norm = normalize_python_decorator_name(node_text_trimmed(*d, src));
                if !norm.is_empty() && !dec_names.contains(&norm) {
                    dec_names.push(norm);
                }
            }
            if !dec_names.is_empty() {
                extracted.set_prop("decorators", dec_names);
            }
        }

        self.pf.add_node(extracted);
        let rel = if enclosing_type.is_some() && parent_id.contains(":Type:") {
            RelationshipKind::HasMethod
        } else if parent_id.contains(":Function:") {
            RelationshipKind::Declares
        } else {
            RelationshipKind::Contains
        };
        self.pf.add_edge(ExtractedEdge::new(parent_id, &id, rel));

        // Record typed parameter bindings and emit sink-scoped Parameter nodes
        if let Some(params) = params_node {
            let body_text = body_opt
                .map(|b| node_text_trimmed(b, src))
                .unwrap_or("");
            self.extract_parameters(params, body_text, &id, name);
        }

        if let Some(enc) = enclosing_type {
            self.semantics.methods.push(MethodSite {
                owner_id: parent_id.to_owned(),
                owner_type_name: enc.to_owned(),
                method_id: id.clone(),
                method_name: name,
                visibility: python_visibility(name),
                line: start_line,
                is_test: self.is_test,
            });
        }

        // Route decorators (with APIRouter prefix) + generic DecoratorSites for ExtensionRegistry
        for dec in decorators {
            self.extract_route_endpoints(*dec, &id);
            if !self.is_test {
                self.push_python_decorator_site(*dec, parent_id, &id, name, false);
            }
        }

        if let Some(ref mut scope_res) = uast_scope_res {
            for sc in &mut scope_res.scopes {
                if sc.scope_kind == ce_uast::ScopeKind::Catch {
                    sc.scope_name = "except";
                }
            }
            emit_uast_scopes(
                self.pf,
                self.ctx.file_path,
                &id,
                &scope_res.scopes,
                self.is_test,
                &mut self.seen_scope_ids,
            );
        }

        if let Some(body) = body_opt {
            self.visit_children(body, &id, enclosing_type, Some(&id));
        }
    }

    pub(super) fn extract_parameters(
        &mut self,
        params: Node<'_>,
        body_text: &str,
        fn_id: &str,
        fn_name: &str,
    ) {
        let src = self.ctx.source;
        let k = kinds();
        let has_sink = !self.is_test
            && !body_text.is_empty()
            && (body_text.contains(".execute(")
                || body_text.contains(".exec(")
                || body_text.contains(".query(")
                || body_text.contains("requests.")
                || body_text.contains("httpx.")
                || body_text.contains(".get(")
                || body_text.contains(".post(")
                || body_text.contains(".put(")
                || body_text.contains(".delete(")
                || body_text.contains(".publish(")
                || body_text.contains(".send(")
                || body_text.contains("open("));
        let mut cursor = params.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let mut idx = 0usize;
        loop {
            let p = cursor.node();
            let (p_line, _) = start_position_1based(p);
            let pid = p.kind_id();
            let extracted: Option<(&str, Option<&str>)> = if pid == k.identifier {
                Some((node_text_trimmed(p, src), None))
            } else if pid == k.typed_parameter {
                let pname = first_child_of_kind_id(p, k.identifier)
                    .or_else(|| first_child_of_kind_id(p, k.list_splat_pattern))
                    .or_else(|| first_child_of_kind_id(p, k.dictionary_splat_pattern))
                    .map(|n| node_text_trimmed(n, src));
                let ptype = p
                    .child_by_field_name("type")
                    .map(|t| node_text_trimmed(t, src));
                pname.map(|n| (n, ptype))
            } else if pid == k.default_parameter {
                p.child_by_field_name("name")
                    .map(|n| (node_text_trimmed(n, src), None))
            } else if pid == k.typed_default_parameter {
                let pname = p
                    .child_by_field_name("name")
                    .map(|n| node_text_trimmed(n, src));
                let ptype = p
                    .child_by_field_name("type")
                    .map(|t| node_text_trimmed(t, src));
                pname.map(|n| (n, ptype))
            } else if pid == k.list_splat_pattern || pid == k.dictionary_splat_pattern {
                Some((node_text_trimmed(p, src), None))
            } else {
                None
            };

            if let Some((pname, ptype)) = extracted
                && !pname.is_empty()
            {
                if pname != "self"
                    && pname != "cls"
                    && let Some(pt) = ptype
                    && !pt.is_empty()
                {
                    self.pf.add_var_binding(pname, pt);
                }
                if !self.is_test && pname != "self" && pname != "cls" {
                    self.pf.fn_params.push(ce_parsers_shared::FnParamSignal {
                        fn_id: fn_id.to_owned(),
                        file_path: self.ctx.file_path.to_owned(),
                        language: "python".to_owned(),
                        index: idx,
                        name: pname.to_owned(),
                        data_type: ptype.unwrap_or("").to_owned(),
                        line: p_line,
                        is_test: self.is_test,
                        nature: None,
                        sink_callee: None,
                    });
                }
                let _ = (has_sink, fn_name, body_text);
                idx += 1;
            }

            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn extract_route_endpoints(&mut self, decorator: Node<'_>, fn_id: &str) {
        let src = self.ctx.source;
        let Some(call) = first_child_of_kind_id(decorator, kinds().call) else {
            return;
        };
        let Some(func) = call.child_by_field_name("function") else {
            return;
        };
        let func_text = node_text_trimmed(func, src);
        let (receiver_opt, method_part) = split_qualifier(func_text);

        // Standalone `@get("/...")` is only treated as HTTP route if Litestar/Starlite is imported
        if receiver_opt.is_none()
            && !(self.has_import_prefix("litestar") || self.has_import_prefix("starlite"))
        {
            return;
        }

        let mut http_methods: Vec<&str> = Vec::new();
        let mut protocol = "REST";
        match method_part {
            "get" => http_methods.push("GET"),
            "post" => http_methods.push("POST"),
            "put" => http_methods.push("PUT"),
            "delete" => http_methods.push("DELETE"),
            "patch" => http_methods.push("PATCH"),
            "options" => http_methods.push("OPTIONS"),
            "head" => http_methods.push("HEAD"),
            "websocket" => {
                http_methods.push("WS");
                protocol = "WS";
            }
            "route" | "api_route" => {
                if let Some(args) = call.child_by_field_name("arguments") {
                    extract_methods_kwarg(args, src, &mut http_methods);
                }
                if http_methods.is_empty() {
                    http_methods.push("GET");
                }
            }
            _ => return,
        }

        let Some(args) = call.child_by_field_name("arguments") else {
            return;
        };
        let Some(raw_route) = extract_first_string_arg(args, src) else {
            return;
        };

        let prefix = receiver_opt
            .and_then(|r| self.router_prefixes.get(r))
            .map(String::as_str)
            .unwrap_or("");
        let route = if prefix.is_empty() {
            raw_route.to_owned()
        } else {
            normalize_http_route(prefix, raw_route)
        };

        let (start_line, end_line) = line_range(decorator);
        let proj = self.ctx.project_id.unwrap_or(self.project_key);

        for method in http_methods {
            let ep_id = self.unique_id(ids::endpoint_id(proj, method, &route), start_line);
            let mut ep_name = String::with_capacity(method.len() + 1 + route.len());
            ep_name.push_str(method);
            ep_name.push(' ');
            ep_name.push_str(&route);

            let ep_node = ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("python")
                .with_line_range(start_line, end_line)
                .with_prop("protocol", protocol)
                .with_prop("http_method", method)
                .with_prop("route", route.as_str());

            self.pf.add_node(ep_node);
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &ep_id,
                RelationshipKind::ExposesEndpoint,
            ));
            self.pf.add_edge(ExtractedEdge::new(
                &ep_id,
                fn_id,
                RelationshipKind::ImplementedBy,
            ));
            self.pf.add_edge(ExtractedEdge::new(
                fn_id,
                &ep_id,
                RelationshipKind::Implements,
            ));
        }
    }

    pub(super) fn visit_import(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let k = kinds();
        let (line, _) = start_position_1based(node);
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.dotted_name {
                let mod_name = node_text_trimmed(child, src);
                if !mod_name.is_empty() {
                    self.record_import(mod_name);
                    self.pf.add_unresolved(
                        UnresolvedRef::new(self.file_id, mod_name, RelationshipKind::DependsOn)
                            .with_line(line)
                            .with_prop("import_kind", "import"),
                    );
                }
            } else if cid == k.aliased_import
                && let Some(name_node) = child.child_by_field_name("name")
            {
                let mod_name = node_text_trimmed(name_node, src);
                if !mod_name.is_empty() {
                    self.record_import(mod_name);
                    self.pf.add_unresolved(
                        UnresolvedRef::new(
                            self.file_id,
                            mod_name,
                            RelationshipKind::DependsOn,
                        )
                        .with_line(line)
                        .with_prop("import_kind", "import"),
                    );
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn visit_import_from(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let k = kinds();
        let (line, _) = start_position_1based(node);
        let module_name = node
            .child_by_field_name("module_name")
            .map(|n| node_text_trimmed(n, src))
            .unwrap_or("");

        if !module_name.is_empty() {
            self.record_import(module_name);
            self.pf.add_unresolved(
                UnresolvedRef::new(self.file_id, module_name, RelationshipKind::DependsOn)
                    .with_line(line)
                    .with_prop("import_kind", "from_import"),
            );
        }

        let mut cursor = node.walk();
        if cursor.goto_first_child() {
            loop {
                let child = cursor.node();
                let is_mod = node
                    .child_by_field_name("module_name")
                    .is_some_and(|m| m.id() == child.id());
                if !is_mod {
                    let cid = child.kind_id();
                    if cid == k.dotted_name {
                        let sym = node_text_trimmed(child, src);
                        if !sym.is_empty() {
                            if !module_name.is_empty() {
                                self.record_import(&format!("{module_name}.{sym}"));
                            }
                            let mut uref = UnresolvedRef::new(
                                self.file_id,
                                sym,
                                RelationshipKind::DependsOn,
                            )
                            .with_line(line)
                            .with_prop("import_kind", "from_import_symbol");
                            if !module_name.is_empty() {
                                uref = uref.with_qualifier(module_name);
                            }
                            self.pf.add_unresolved(uref);
                        }
                    } else if cid == k.aliased_import
                        && let Some(name_node) = child.child_by_field_name("name")
                    {
                        let sym = node_text_trimmed(name_node, src);
                        if !sym.is_empty() {
                            if !module_name.is_empty() {
                                self.record_import(&format!("{module_name}.{sym}"));
                            }
                            let mut uref = UnresolvedRef::new(
                                self.file_id,
                                sym,
                                RelationshipKind::DependsOn,
                            )
                            .with_line(line)
                            .with_prop("import_kind", "from_import_symbol");
                            if !module_name.is_empty() {
                                uref = uref.with_qualifier(module_name);
                            }
                            self.pf.add_unresolved(uref);
                        }
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }
    }

    pub(super) fn visit_call(&mut self, node: Node<'_>, caller_id: &str) {
        let src = self.ctx.source;
        let k = kinds();
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        let (line, col) = start_position_1based(node);
        let full_callee = node_text_trimmed(func, src);

        let fid = func.kind_id();
        let (receiver, method): (&'a str, &'a str) = if fid == k.identifier {
            let name = node_text_trimmed(func, src);
            if !name.is_empty() {
                self.pf.add_unresolved(
                    UnresolvedRef::new(caller_id, name, RelationshipKind::Calls)
                        .with_line(line),
                );
            }
            ("", name)
        } else if fid == k.attribute {
            let attr = func
                .child_by_field_name("attribute")
                .map(|n| node_text_trimmed(n, src))
                .unwrap_or("");
            let obj = func
                .child_by_field_name("object")
                .map(|n| node_text_trimmed(n, src))
                .unwrap_or("");
            if !attr.is_empty() {
                let mut uref = UnresolvedRef::new(caller_id, attr, RelationshipKind::Calls)
                    .with_line(line);
                if !obj.is_empty() {
                    uref = uref.with_qualifier(obj);
                }
                self.pf.add_unresolved(uref);
            }
            (obj, attr)
        } else {
            ("", full_callee)
        };

        // Extract arguments for both CallLiteral emission and CallSite collection
        let mut call_args: Vec<CallArg<'a>> = Vec::new();
        if let Some(args_node) = node.child_by_field_name("arguments") {
            let mut cursor = args_node.walk();
            if cursor.goto_first_child() {
                let mut arg_idx = 0usize;
                loop {
                    let child = cursor.node();
                    let value_node = if child.kind_id() == k.keyword_argument {
                        child.child_by_field_name("value")
                    } else if !child.is_named() {
                        None
                    } else {
                        Some(child)
                    };

                    if let Some(val) = value_node {
                        let raw = node_text_trimmed(val, src);
                        let (lit_line, lit_col) = start_position_1based(val);
                        let vid = val.kind_id();
                        let (str_val, is_numeric) = if vid == k.string {
                            let unq = unquote_python_string(raw).map(str::to_owned);
                            let is_fstring = is_python_fstring(val, raw);
                            let lit_value: Option<String> = if is_fstring {
                                None
                            } else if has_python_string_prefix(raw) {
                                Some(raw.to_owned())
                            } else {
                                unq.clone()
                            };
                            if let Some(ref s) = lit_value && !s.trim().is_empty() {
                                emit_call_literal_node(
                                    self.pf,
                                    self.ctx.file_path,
                                    caller_id,
                                    method,
                                    s,
                                    false,
                                    arg_idx,
                                    lit_line,
                                    lit_col,
                                    false,
                                    self.is_test,
                                );
                            }
                            (unq, false)
                        } else if vid == k.concatenated_string {
                            (unquote_python_string(raw).map(str::to_owned), false)
                        } else if vid == k.integer || vid == k.float {
                            // Numeric literals are not emitted as CallLiteral (matching C#).
                            (None, true)
                        } else if vid == k.call {
                            // Unwrap SQLAlchemy `text("SELECT ...")` so SQL sink rules see the SQL string
                            let inner = unwrap_sql_text_call(val, src).map(str::to_owned);
                            (inner, false)
                        } else {
                            (None, false)
                        };

                        self.pf.record_call_slice(
                            caller_id,
                            full_callee,
                            method,
                            arg_idx as u32,
                            raw,
                            lit_line,
                            lit_col,
                            self.is_test,
                        );
                        if call_args.len() < MAX_CALL_SITE_ARGS {
                            call_args.push(CallArg {
                                raw,
                                string_value: str_val,
                                is_numeric,
                            });
                        }
                        arg_idx += 1;
                    }

                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }

        // Django URL routing: `path("users/", views.list_users)` / `re_path(...)` / `url(...)`
        if !self.is_test && is_django_url_call(full_callee, method, self.has_import_prefix("django")) {
            self.extract_django_url_endpoint(node, &call_args);
        }

        // Celery receiver-named dispatch: `send_email.delay(...)` / `send_email.apply_async(...)`
        if !self.is_test
            && !receiver.is_empty()
            && matches!(method, "delay" | "apply_async")
            && self.has_import_prefix("celery")
        {
            let task_leaf = receiver.rsplit('.').next().unwrap_or(receiver);
            let tid = ids::topic_id("celery", task_leaf);
            self.pf.add_node(
                ExtractedNode::new(&tid, NodeKind::Topic, task_leaf)
                    .with_prop("broker", json!("celery")),
            );
            self.pf
                .add_edge(ExtractedEdge::new(caller_id, &tid, RelationshipKind::Publishes));
        }

        // Record CallSite for declarative library extensions
        if !method.is_empty() {
            self.semantics.calls.push(CallSite {
                receiver,
                method,
                full_callee,
                args: call_args,
                line,
                col,
                enclosing_id: caller_id.to_owned(),
            });
        }
    }

    pub(super) fn extract_django_url_endpoint(&mut self, call_node: Node<'_>, args: &[CallArg<'_>]) {
        let Some(raw_route) = args.first().and_then(|a| a.string_value.as_deref()) else {
            return;
        };
        let cleaned = raw_route.trim_start_matches('^').trim_end_matches('$');
        let route = normalize_http_route("", cleaned);
        let (start_line, end_line) = line_range(call_node);
        let proj = self.ctx.project_id.unwrap_or(self.project_key);
        let ep_id = self.unique_id(ids::endpoint_id(proj, "GET", &route), start_line);

        self.pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("GET {route}"))
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("python")
                .with_line_range(start_line, end_line)
                .with_prop("protocol", "REST")
                .with_prop("http_method", "GET")
                .with_prop("route", route.as_str())
                .with_prop("framework", "django"),
        );
        self.pf.add_edge(ExtractedEdge::new(
            self.file_id,
            &ep_id,
            RelationshipKind::ExposesEndpoint,
        ));

        if let Some(handler_arg) = args.get(1) {
            let handler_raw = handler_arg.raw.trim();
            let handler_name = handler_raw
                .strip_suffix(".as_view()")
                .unwrap_or(handler_raw)
                .rsplit('.')
                .next()
                .unwrap_or(handler_raw);
            if !handler_name.is_empty() && !handler_name.starts_with("include(") {
                self.pf.add_unresolved(
                    UnresolvedRef::new(&ep_id, handler_name, RelationshipKind::Calls)
                        .with_line(start_line),
                );
            }
        }
    }

    pub(super) fn check_main_guard(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let Some(cond) = node.child_by_field_name("condition") else {
            return;
        };
        let cond_text = node_text(cond, src);
        if cond_text.contains("__name__") && cond_text.contains("__main__") {
            if self.is_test {
                return;
            }
            let (start_line, end_line) = line_range(node);
            let start_col = node.start_position().column + 1;
            let proj = self.ctx.project_name.unwrap_or(self.project_key);
            let file_name = self.ctx.file_name();
            let ep_id = self.unique_id(
                ids::entrypoint_id(proj, "script-main", file_name),
                start_line,
            );

            self.pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, file_name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("python")
                    .with_line_range(start_line, end_line)
                    .with_prop("start_col", start_col as i64)
                    .with_prop("entry_type", "script-main"),
            );
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            ));
        }
    }
}
