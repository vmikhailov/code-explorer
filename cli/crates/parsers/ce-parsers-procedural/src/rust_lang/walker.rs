use super::*;

impl<'a, 'pf> RustWalkState<'a, 'pf> {
    pub(super) fn visit_impl(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_mod: Option<&str>,
        attrs: &[Node<'_>],
        in_test: bool,
    ) {
        let src = self.ctx.source;
        let (start_line, _) = line_range(node);
        let target_raw = node
            .child_by_field_name("type")
            .map(|n| strip_rust_generics(node_text_trimmed(n, src)))
            .unwrap_or("");
        let (_, target_short) = split_rust_path(target_raw);

        let trait_raw = node
            .child_by_field_name("trait")
            .map(|n| strip_rust_generics(node_text_trimmed(n, src)));

        let local_type_id = if let Some(existing) = self.local_types.get(target_short).cloned() {
            Some(existing)
        } else if !target_short.is_empty() {
            let (sline, eline) = line_range(node);
            let syn_id = ids::type_id(self.ctx.file_path, target_short);
            let mut syn_node = ExtractedNode::new(&syn_id, NodeKind::Type, target_short)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("rust")
                .with_symbol(target_short)
                .with_visibility("private")
                .with_line_range(sline, eline)
                .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
                .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
                .with_prop("type_kind", "struct")
                .with_prop("is_exported", true)
                .with_prop("is_test", in_test);
            if let Some(attr_str) = extract_rust_attr_names(attrs, src) {
                syn_node.set_prop("attributes", attr_str);
            }
            self.pf.add_node(syn_node);
            self.pf
                .add_edge(ExtractedEdge::new(parent_id, &syn_id, RelationshipKind::Contains));
            self.local_types.insert(target_short, syn_id.clone());
            Some(syn_id)
        } else {
            None
        };

        // Detect special impl attributes (Tonic gRPC, async-graphql/Juniper)
        let impl_special = detect_impl_special_kind(attrs, trait_raw, self.imports, src);

        // Trait implementation -> IMPLEMENTS edge
        if let Some(tr) = trait_raw
            && !tr.is_empty() {
                let (tq, tname) = split_rust_path(tr);
                let from_id = local_type_id.as_deref().unwrap_or(self.file_id);
                let mut uref = UnresolvedRef::new(from_id, tname, RelationshipKind::Implements)
                    .with_line(start_line)
                    .with_prop("impl_target", target_short);
                if let Some(q) = tq {
                    uref = uref.with_qualifier(q);
                } else if local_type_id.is_none() && !target_short.is_empty() {
                    uref = uref.with_qualifier(target_short);
                }
                self.pf.add_unresolved(uref);
            }

        let owner_id = local_type_id.as_deref().unwrap_or(parent_id);
        let enclosing_type = if target_short.is_empty() {
            None
        } else {
            Some(target_short)
        };

        if let Some(body) = node.child_by_field_name("body") {
            let mut cursor = body.walk();
            if cursor.goto_first_child() {
                let mut pending_attrs: Vec<Node<'_>> = Vec::new();
                loop {
                    let child = cursor.node();
                    let k = kinds();
                    let cid = child.kind_id();
                    if cid == k.attribute_item {
                        pending_attrs.push(child);
                    } else if cid == k.function_item {
                        let fn_attrs = std::mem::take(&mut pending_attrs);
                        self.visit_function(
                            child,
                            owner_id,
                            enclosing_mod,
                            enclosing_type,
                            &fn_attrs,
                            trait_raw,
                            impl_special,
                            in_test,
                        );
                    } else {
                        let other_attrs = std::mem::take(&mut pending_attrs);
                        self.visit_node(
                            child,
                            owner_id,
                            enclosing_mod,
                            enclosing_type,
                            None,
                            &other_attrs,
                            in_test,
                            "",
                        );
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn visit_function(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_mod: Option<&str>,
        enclosing_type: Option<&str>,
        attrs: &[Node<'_>],
        impl_trait: Option<&str>,
        impl_special: ImplSpecialKind,
        in_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let fn_is_test = in_test || has_rust_test_attr(attrs, src);
        let qualified = match enclosing_type {
            Some(t) => join_rust_path(Some(t), name),
            None => join_rust_path(enclosing_mod, name),
        };
        let id = self.unique_id(ids::function_id(self.ctx.file_path, name), start_line);
        let body_opt = node.child_by_field_name("body");
        let uast_scope_res = body_opt.map(|body| {
            self.uast_arena.clear();
            let uast_root = uast::convert_rust_body_to_uast(&mut self.uast_arena, body, src);
            ce_uast::enricher::analyze_function_body_scopes(&self.uast_arena, uast_root, src)
        });
        let cc = uast_scope_res
            .as_ref()
            .map(|r| r.metrics.cyclomatic_complexity)
            .unwrap_or(1);
        let sig = node_text(node, src).split('{').next().unwrap_or("");
        let is_async = sig.contains("async fn");
        let is_unsafe = sig.contains("unsafe fn") || sig.contains("unsafe async fn");
        let vis = rust_visibility(node, src);

        let mut extracted = ExtractedNode::new(&id, NodeKind::Function, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("rust")
            .with_symbol(&qualified)
            .with_visibility(vis)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_complexity(cc)
            .with_prop("is_method", enclosing_type.is_some())
            .with_prop("is_async", is_async)
            .with_prop("is_unsafe", is_unsafe)
            .with_prop("is_test", fn_is_test);

        if vis == "pub" {
            extracted.set_prop("is_exported", true);
        }
        if let Some(attr_str) = extract_rust_attr_names(attrs, src) {
            extracted.set_prop("attributes", attr_str);
        }
        if let Some(tr) = impl_trait {
            extracted.set_prop("trait", tr);
        }
        if let Some(params) = node.child_by_field_name("parameters") {
            extracted.set_prop("parameter_count", count_rust_params(params));
        }
        if let Some(res) = uast_scope_res.as_ref() {
            ce_parsers_shared::apply_uast_scope_metrics(&mut extracted, &res.metrics);
        }

        self.pf.add_node(extracted);
        let rel = if enclosing_type.is_some() && parent_id != self.file_id {
            RelationshipKind::HasMethod
        } else {
            RelationshipKind::Contains
        };
        self.pf.add_edge(ExtractedEdge::new(parent_id, &id, rel));

        // Extract Parameter nodes
        if let Some(params) = node.child_by_field_name("parameters") {
            self.extract_rust_parameters(params, &id, name, fn_is_test);
        }

        // Top-level main entrypoint
        if name == "main" && enclosing_type.is_none() && !fn_is_test {
            let ep_id = self.unique_id(
                ids::entrypoint_id(self.project_key, "main-method", self.ctx.file_name()),
                start_line,
            );
            self.pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("rust")
                    .with_line_range(start_line, end_line),
            );
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            ));
            self.pf.add_edge(ExtractedEdge::new(
                &ep_id,
                &id,
                RelationshipKind::ImplementedBy,
            ));
        }

        // Tonic gRPC server method or GraphQL resolver
        if !fn_is_test {
            match impl_special {
                ImplSpecialKind::TonicGrpc => {
                    if let Some(tr) = impl_trait {
                        let (_, trait_short) = split_rust_path(tr);
                        let rpc_route = format!("/{trait_short}/{name}");
                        let ep_id = self.unique_id(
                            ids::endpoint_id(self.project_key, "RPC", &rpc_route),
                            start_line,
                        );
                        self.pf.add_node(
                            ExtractedNode::new(
                                &ep_id,
                                NodeKind::Endpoint,
                                format!("RPC:{rpc_route}"),
                            )
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path)
                            .with_language("rust")
                            .with_line_range(start_line, end_line)
                            .with_prop("protocol", "gRPC")
                            .with_prop("framework", "tonic")
                            .with_prop("rpc_service", trait_short)
                            .with_prop("rpc_method", name)
                            .with_prop("route", rpc_route.as_str()),
                        );
                        self.pf.add_edge(ExtractedEdge::new(
                            self.file_id,
                            &ep_id,
                            RelationshipKind::ExposesEndpoint,
                        ));
                        self.pf.add_edge(ExtractedEdge::new(
                            &ep_id,
                            &id,
                            RelationshipKind::ImplementedBy,
                        ));
                        self.pf.add_edge(ExtractedEdge::new(
                            &id,
                            &ep_id,
                            RelationshipKind::Implements,
                        ));
                    }
                }
                ImplSpecialKind::GraphQlQuery | ImplSpecialKind::GraphQlSubscription => {
                    let op = if impl_special == ImplSpecialKind::GraphQlSubscription {
                        "SUBSCRIPTION"
                    } else {
                        "QUERY"
                    };
                    let route = format!("/graphql/{name}");
                    let ep_id = self.unique_id(
                        ids::endpoint_id(self.project_key, op, &route),
                        start_line,
                    );
                    self.pf.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{op} {name}"))
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path)
                            .with_language("rust")
                            .with_line_range(start_line, end_line)
                            .with_prop("protocol", "GraphQL")
                            .with_prop("framework", "async-graphql")
                            .with_prop("route", route.as_str()),
                    );
                    self.pf.add_edge(ExtractedEdge::new(
                        self.file_id,
                        &ep_id,
                        RelationshipKind::ExposesEndpoint,
                    ));
                    self.pf.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &id,
                        RelationshipKind::ImplementedBy,
                    ));
                }
                ImplSpecialKind::None => {}
            }

            // Record function attributes as DecoratorSites for declarative web framework rules
            self.push_rust_decorator_sites(attrs, self.file_id, &id, name, false);
            for attr in attrs {
                self.extract_rust_attr_route(*attr, &id, name);
            }
        }

        if let Some(ref scope_res) = uast_scope_res {
            emit_uast_scopes(
                self.pf,
                self.ctx.file_path,
                &id,
                &scope_res.scopes,
                fn_is_test,
                &mut self.seen_scope_ids,
            );
        }

        if let Some(body) = body_opt {
            self.visit_children(
                body,
                &id,
                enclosing_mod,
                enclosing_type,
                Some(&id),
                fn_is_test,
                "",
            );
        }
    }

    pub(super) fn visit_function_signature(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        attrs: &[Node<'_>],
        in_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let qualified = join_rust_path(enclosing_type, name);
        let id = self.unique_id(ids::function_id(self.ctx.file_path, name), start_line);
        let sig = node_text(node, src);
        let is_async = sig.contains("async fn");
        let is_unsafe = sig.contains("unsafe fn") || sig.contains("unsafe async fn");
        let vis = rust_visibility(node, src);

        let mut extracted = ExtractedNode::new(&id, NodeKind::Function, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("rust")
            .with_symbol(&qualified)
            .with_visibility(vis)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_complexity(1)
            .with_prop("is_method", true)
            .with_prop("is_trait_method", true)
            .with_prop("is_async", is_async)
            .with_prop("is_unsafe", is_unsafe)
            .with_prop("is_test", in_test);
        if vis == "pub" {
            extracted.set_prop("is_exported", true);
        }
        if let Some(attr_str) = extract_rust_attr_names(attrs, src) {
            extracted.set_prop("attributes", attr_str);
        }

        if let Some(params) = node.child_by_field_name("parameters") {
            extracted.set_prop("parameter_count", count_rust_params(params));
        }
        self.pf.add_node(extracted);
        self.pf.add_edge(ExtractedEdge::new(
            parent_id,
            &id,
            RelationshipKind::HasMethod,
        ));

        if let Some(params) = node.child_by_field_name("parameters") {
            self.extract_rust_parameters(params, &id, name, in_test);
        }
    }

    pub(super) fn extract_rust_parameters(
        &mut self,
        params: Node<'_>,
        fn_id: &str,
        fn_name: &str,
        is_test: bool,
    ) {
        let src = self.ctx.source;
        let mut cursor = params.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let mut idx = 0usize;
        loop {
            let child = cursor.node();
            if child.kind_id() == kinds().parameter {
                let pname = child_by_field_text(child, "pattern", src)
                    .map(|p| p.trim_start_matches("mut ").trim())
                    .unwrap_or("_");
                let ptype = child_by_field_text(child, "type", src);
                let is_web_extractor = ptype.is_some_and(|t| {
                    t.contains("Path<")
                        || t.contains("Query<")
                        || t.contains("Json<")
                        || t.contains("Form<")
                        || t.contains("State<")
                        || t.contains("Extension<")
                        || t.contains("HeaderMap")
                        || t.contains("HttpRequest")
                        || t.contains("Request<")
                });
                if !is_test && pname != "_" {
                    let (line, _) = start_position_1based(child);
                    self.pf.fn_params.push(ce_parsers_shared::FnParamSignal {
                        fn_id: fn_id.to_owned(),
                        file_path: self.ctx.file_path.to_owned(),
                        language: "rust".to_owned(),
                        index: idx,
                        name: pname.to_owned(),
                        data_type: ptype.unwrap_or("").to_owned(),
                        line,
                        is_test,
                        nature: if is_web_extractor {
                            Some(ce_parsers_shared::ParameterNature::UrlOrRoute)
                        } else {
                            None
                        },
                        sink_callee: None,
                    });
                }
                let _ = fn_name;
                idx += 1;
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn extract_rust_attr_route(&mut self, attr: Node<'_>, fn_id: &str, _fn_name: &str) {
        let src = self.ctx.source;
        let text = node_text_trimmed(attr, src);
        let inner = text
            .trim_start_matches("#[")
            .trim_end_matches(']')
            .trim();
        let (attr_name, rest) = match inner.split_once('(') {
            Some((a, r)) => (a.trim(), Some(r)),
            None => (inner, None),
        };
        let short_name = attr_name.rsplit("::").next().unwrap_or(attr_name).trim();

        let (method, route_owned, framework) = match short_name {
            "route" => {
                // Actix-web #[route("/path", method = "GET")]
                let Some(rest) = rest else { return };
                let Some(route) = extract_quoted_str(rest) else {
                    return;
                };
                if !route.starts_with('/') {
                    return;
                }
                let m = extract_named_attr_value(rest, "method")
                    .map(|v| v.to_ascii_uppercase())
                    .unwrap_or_else(|| "GET".to_owned());
                (m, route.to_owned(), "actix-web")
            }
            "endpoint" | "oai" | "api_operation" => {
                // Dropshot #[endpoint { method = GET, path = "/items" }] or Poem #[oai(path = "/...", method = "get")]
                let body = rest.unwrap_or(inner);
                let Some(route) = extract_named_attr_value(body, "path")
                    .or_else(|| extract_named_attr_value(body, "uri"))
                else {
                    return;
                };
                let m = extract_named_attr_value(body, "method")
                    .map(|v| v.to_ascii_uppercase())
                    .unwrap_or_else(|| "GET".to_owned());
                (m, normalize_http_route("", &route), "poem-dropshot")
            }
            _ => return,
        };

        let (start_line, end_line) = line_range(attr);
        self.emit_http_endpoint(
            &method,
            &route_owned,
            framework,
            start_line,
            end_line,
            Some(fn_id),
            None,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_http_endpoint(
        &mut self,
        method: &str,
        route: &str,
        framework: &str,
        start_line: u32,
        end_line: u32,
        handler_fn_id: Option<&str>,
        handler_name: Option<&str>,
        enclosing_fn_id: Option<&str>,
    ) {
        let ep_id = self.unique_id(ids::endpoint_id(self.project_key, method, route), start_line);
        let ep_name = format!("{method} {route}");

        self.pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("rust")
                .with_line_range(start_line, end_line)
                .with_prop("protocol", "REST")
                .with_prop("http_method", method)
                .with_prop("route", route)
                .with_prop("framework", framework),
        );
        self.pf.add_edge(ExtractedEdge::new(
            self.file_id,
            &ep_id,
            RelationshipKind::ExposesEndpoint,
        ));
        if let Some(enc) = enclosing_fn_id {
            self.pf
                .add_edge(ExtractedEdge::new(enc, &ep_id, RelationshipKind::Exposes));
        }
        if let Some(fn_id) = handler_fn_id {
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
        } else if let Some(hname) = handler_name
            && !hname.is_empty() {
                self.pf.add_unresolved(
                    UnresolvedRef::new(&ep_id, hname, RelationshipKind::ImplementedBy)
                        .with_line(start_line),
                );
            }
    }

    pub(super) fn visit_use_declaration(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let (line, _) = start_position_1based(node);
        if let Some(arg) = node.child_by_field_name("argument") {
            let mut paths = Vec::new();
            collect_use_paths(arg, src, "", &mut paths);
            for path in paths {
                if !path.is_empty() {
                    self.record_import(&path);
                    self.pf.add_unresolved(
                        UnresolvedRef::new(self.file_id, path, RelationshipKind::DependsOn)
                            .with_line(line)
                            .with_prop("import_kind", "use"),
                    );
                }
            }
        }
    }

    /// Visits a `call_expression`:
    /// - emits `Calls` `UnresolvedRef`
    /// - emits `CallLiteral` nodes for string/numeric literal arguments
    /// - records `CallSite` for semantic extensions
    /// - handles Axum `.route()`/`.nest()`, Actix fluent `web::get().to(...)`, Poem `.at()`
    ///
    /// Returns `Some(new_route_prefix)` if this call is a `.nest("/api", ...)` or `web::scope("/api")`
    /// so nested child calls inherit the prefix.
    pub(super) fn visit_call(
        &mut self,
        node: Node<'_>,
        caller_id: &str,
        in_test: bool,
        route_prefix: &str,
    ) -> Option<String> {
        let src = self.ctx.source;
        let func = node.child_by_field_name("function")?;
        let (line, col) = start_position_1based(node);
        let (_, end_line) = line_range(node);

        let (receiver, method, full_callee) = extract_rust_callee(func, src);

        if !method.is_empty() {
            let mut uref =
                UnresolvedRef::new(caller_id, method, RelationshipKind::Calls).with_line(line);
            if !receiver.is_empty() {
                uref = uref.with_qualifier(receiver);
            }
            self.pf.add_unresolved(uref);
        }

        // Extract arguments for CallLiteral + CallSite
        let args_node = node.child_by_field_name("arguments");
        let mut call_args: Vec<CallArg<'a>> = Vec::new();
        let mut raw_arg_nodes: Vec<Node<'_>> = Vec::new();

        if let Some(an) = args_node {
            let mut cursor = an.walk();
            if cursor.goto_first_child() {
                let mut arg_idx = 0usize;
                loop {
                    let child = cursor.node();
                    if child.is_named() {
                        raw_arg_nodes.push(child);
                        let raw = node_text_trimmed(child, src);
                        let (str_val, is_num) = extract_rust_literal(child, src);
                        if let Some(ref sv) = str_val {
                            let (ll, lc) = start_position_1based(child);
                            let lit_callee = if func.kind_id() == kinds().scoped_identifier {
                                full_callee
                            } else {
                                method
                            };
                            emit_call_literal_node(
                                self.pf,
                                self.ctx.file_path,
                                caller_id,
                                lit_callee,
                                sv,
                                false,
                                arg_idx,
                                ll,
                                lc,
                                false,
                                in_test,
                            );
                        }
                        let (al, ac) = start_position_1based(child);
                        self.pf.record_call_slice(
                            caller_id,
                            full_callee,
                            method,
                            arg_idx as u32,
                            raw,
                            al,
                            ac,
                            in_test,
                        );
                        if call_args.len() < MAX_CALL_SITE_ARGS {
                            call_args.push(CallArg {
                                raw,
                                string_value: str_val,
                                is_numeric: is_num,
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

        // Framework route extraction (Axum, Actix fluent, Poem, Salvo)
        let mut next_prefix: Option<String> = None;
        if !in_test {
            match method {
                "nest" | "nest_service" | "scope" => {
                    if let Some(seg) = call_args
                        .first()
                        .and_then(|a| a.string_value.as_deref())
                        .filter(|s| s.starts_with('/'))
                    {
                        next_prefix = Some(normalize_http_route(route_prefix, seg));
                    }
                }
                "route" | "route_service" | "at" => {
                    if raw_arg_nodes.len() >= 2
                        && let Some(raw_path) = call_args
                            .first()
                            .and_then(|a| a.string_value.as_deref())
                            .filter(|s| s.starts_with('/'))
                        {
                            let full_route = normalize_http_route(route_prefix, raw_path);
                            let mut handlers = Vec::new();
                            extract_axum_or_actix_method_routers(
                                raw_arg_nodes[1],
                                src,
                                &mut handlers,
                            );
                            if !handlers.is_empty() {
                                let fw = if method == "at" {
                                    "poem"
                                } else if node_text(raw_arg_nodes[1], src).contains("web::") {
                                    "actix-web"
                                } else {
                                    "axum"
                                };
                                for (http_method, hname) in handlers {
                                    self.emit_http_endpoint(
                                        &http_method,
                                        &full_route,
                                        fw,
                                        line,
                                        end_line,
                                        None,
                                        if hname.is_empty() { None } else { Some(&hname) },
                                        Some(caller_id),
                                    );
                                }
                                // Skip pushing to generic CallSite so ExtensionRegistry doesn't
                                // duplicate a generic `REQUEST /path` endpoint.
                                return next_prefix;
                            }
                        }
                }
                "to" => {
                    // Actix-web standalone `web::get().to(handler)` (skip when already handled by parent `.route(...)`)
                    let recv_lower = receiver.to_ascii_lowercase();
                    if recv_lower.contains("web::") && !is_arg_of_route_call(node, src) {
                        let http_method = infer_actix_web_method(&recv_lower);
                        let hname = call_args
                            .first()
                            .map(|a| clean_rust_handler_name(a.raw))
                            .unwrap_or("");
                        let route = if route_prefix.is_empty() {
                            "/"
                        } else {
                            route_prefix
                        };
                        self.emit_http_endpoint(
                            http_method,
                            route,
                            "actix-web",
                            line,
                            end_line,
                            None,
                            if hname.is_empty() { None } else { Some(hname) },
                            Some(caller_id),
                        );
                    }
                }
                _ => {}
            }
        }

        if !in_test && !method.is_empty() {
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

        next_prefix
    }

    /// Visits a `macro_invocation` (e.g. `sqlx::query!("SELECT ...")`, `diesel::table! { users ... }`).
    pub(super) fn visit_macro_invocation(&mut self, node: Node<'_>, caller_id: &str, in_test: bool) {
        let src = self.ctx.source;
        let Some(macro_node) = node.child_by_field_name("macro") else {
            return;
        };
        let macro_path = node_text_trimmed(macro_node, src);
        if macro_path.is_empty() {
            return;
        }
        let (line, col) = start_position_1based(node);
        let (recv_opt, short_name) = split_rust_path(macro_path);
        let receiver = recv_opt.unwrap_or("");

        let k = kinds();
        // Diesel `table! { users (id) { ... } }` or `diesel::table! { ... }`
        if !in_test && short_name == "table" {
            if let Some(tt) = first_child_of_kind_id(node, k.token_tree)
                && let Some(tname) = extract_diesel_table_macro_name(tt, src) {
                    self.emit_orm_table(caller_id, &tname, "diesel", line);
                }
            return;
        }

        // Collect string/numeric literals and CallSite args from token_tree for macros like `sqlx::query!`
        let Some(tt) = first_child_of_kind_id(node, k.token_tree) else {
            return;
        };

        let mut call_args: Vec<CallArg<'a>> = Vec::new();
        let mut cursor = tt.walk();
        if cursor.goto_first_child() {
            let mut arg_idx = 0usize;
            loop {
                let child = cursor.node();
                if child.is_named() {
                    let raw = node_text_trimmed(child, src);
                    let (str_val, is_num) = extract_rust_literal(child, src);
                    if let Some(ref sv) = str_val {
                        let (ll, lc) = start_position_1based(child);
                        let macro_callee = format!("{macro_path}!");
                        emit_call_literal_node(
                            self.pf,
                            self.ctx.file_path,
                            caller_id,
                            &macro_callee,
                            sv,
                            false,
                            arg_idx,
                            ll,
                            lc,
                            false,
                            in_test,
                        );
                    }
                    if (str_val.is_some() || is_num || child.kind_id() == k.identifier)
                        && call_args.len() < MAX_CALL_SITE_ARGS
                    {
                        call_args.push(CallArg {
                            raw,
                            string_value: str_val,
                            is_numeric: is_num,
                        });
                        arg_idx += 1;
                    }
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }

        // Only push macro CallSites that are relevant to semantic extensions (e.g. sqlx::query!)
        if !in_test
            && (short_name == "query"
                || short_name == "query_as"
                || short_name == "query_scalar"
                || receiver.contains("sqlx"))
        {
            let method_bang = match short_name {
                "query" => "query!",
                "query_as" => "query_as!",
                "query_scalar" => "query_scalar!",
                other => other,
            };
            self.semantics.calls.push(CallSite {
                receiver,
                method: method_bang,
                full_callee: macro_path,
                args: call_args,
                line,
                col,
                enclosing_id: caller_id.to_owned(),
            });
        }
    }
}

pub(super) fn extract_rust_callee<'a>(func: Node<'_>, src: &'a str) -> (&'a str, &'a str, &'a str) {
    let k = kinds();
    let full = node_text_trimmed(func, src);
    let fid = func.kind_id();
    if fid == k.identifier {
        ("", full, full)
    } else if fid == k.field_expression {
        let field = func
            .child_by_field_name("field")
            .map(|n| node_text_trimmed(n, src))
            .unwrap_or("");
        let val = func
            .child_by_field_name("value")
            .map(|n| node_text_trimmed(n, src))
            .unwrap_or("");
        (val, field, full)
    } else if fid == k.scoped_identifier {
        let name = func
            .child_by_field_name("name")
            .map(|n| node_text_trimmed(n, src))
            .unwrap_or("");
        let path = func
            .child_by_field_name("path")
            .map(|n| node_text_trimmed(n, src))
            .unwrap_or("");
        (path, name, full)
    } else if fid == k.generic_function {
        if let Some(inner) = func.child_by_field_name("function") {
            let (r, m, _) = extract_rust_callee(inner, src);
            (r, m, full)
        } else {
            let (q, name) = split_rust_path(full);
            (q.unwrap_or(""), name, full)
        }
    } else {
        ("", "", full)
    }
}

pub(super) fn extract_rust_literal(node: Node<'_>, src: &str) -> (Option<String>, bool) {
    let k = kinds();
    let nid = node.kind_id();
    if nid == k.string_literal {
        let raw = node_text_trimmed(node, src);
        let inner = raw
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(raw);
        (Some(inner.to_owned()), false)
    } else if nid == k.raw_string_literal {
        let raw = node_text_trimmed(node, src);
        let trimmed = raw.trim_start_matches('r').trim_start_matches('#');
        let inner = trimmed
            .strip_prefix('"')
            .and_then(|s| s.trim_end_matches('#').strip_suffix('"'))
            .unwrap_or(raw);
        (Some(inner.to_owned()), false)
    } else if nid == k.integer_literal || nid == k.float_literal {
        (None, true)
    } else {
        (None, false)
    }
}
