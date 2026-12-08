use super::*;

impl<'a, 'pf> GoWalkState<'a, 'pf> {
    pub(super) fn visit_type_declaration(&mut self, node: Node<'_>, parent_id: &str) {
        let src = self.ctx.source;
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let k = kinds();
        loop {
            let spec = cursor.node();
            let sid = spec.kind_id();
            if (sid == k.type_spec || sid == k.type_alias)
                && let Some(name) = child_by_field_text(spec, "name", src) {
                    let (start_line, end_line) = line_range(spec);
                    let id = self
                        .local_types
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| {
                            self.unique_id(ids::type_id(self.ctx.file_path, name), start_line)
                        });

                    let type_node = spec.child_by_field_name("type");
                    let type_kind = match type_node.map(|t| t.kind_id()) {
                        Some(tid) if tid == k.interface_type => "interface",
                        _ => "class",
                    };

                    let mut extracted = ExtractedNode::new(&id, NodeKind::Type, name)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_language("go")
                        .with_symbol(qualify_pkg(self.package_name, name))
                        .with_visibility(go_visibility(name))
                        .with_line_range(start_line, end_line)
                        .with_prop("start_col", (spec.start_position().column as u32).saturating_add(1))
                        .with_prop("end_col", (spec.end_position().column as u32).saturating_add(1))
                        .with_prop("type_kind", type_kind)
                        .with_prop("is_test", self.is_test);

                    if let Some(pkg) = self.package_name {
                        extracted.set_prop("package", pkg);
                    }

                    self.pf.add_node(extracted);
                    self.pf
                        .add_edge(ExtractedEdge::new(parent_id, &id, RelationshipKind::Contains));

                    if let Some(tn) = type_node {
                        let tnid = tn.kind_id();
                        if tnid == k.struct_type {
                            self.extract_struct_fields(tn, &id, name);
                        } else if tnid == k.interface_type {
                            self.extract_interface_members(tn, &id, name);
                        }
                    }
                }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn extract_struct_fields(&mut self, struct_node: Node<'_>, struct_id: &str, _struct_name: &str) {
        let src = self.ctx.source;
        let k = kinds();
        let Some(field_list) = first_child_of_kind_id(struct_node, k.field_declaration_list) else {
            return;
        };
        let mut cursor = field_list.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let child = cursor.node();
            if child.kind_id() == k.field_declaration {
                let (sline, _) = line_range(child);
                if !self.is_test {
                    let field_raw = node_text_trimmed(child, src);
                    if let Some(ev_type) = extract_go_event_type_tag(field_raw) {
                        let tid = ids::topic_id("gcp", ev_type);
                        self.pf.add_node(
                            ExtractedNode::new(&tid, NodeKind::Topic, ev_type)
                                .with_path(self.ctx.file_path)
                                .with_file_path(self.ctx.file_path)
                                .with_prop("broker", "gcp"),
                        );
                        self.pf.add_edge(ExtractedEdge::new(
                            struct_id,
                            &tid,
                            RelationshipKind::Consumes,
                        ));
                    }
                }
                let field_type = child
                    .child_by_field_name("type")
                    .map(|n| node_text_trimmed(n, src));
                let mut has_named_field = false;

                let mut fc = child.walk();
                if fc.goto_first_child() {
                    loop {
                        let fnode = fc.node();
                        if fnode.kind_id() == k.field_identifier {
                            has_named_field = true;
                            if let Some(ft) = field_type {
                                let fname = node_text_trimmed(fnode, src);
                                if !fname.is_empty() && !ft.is_empty() {
                                    self.pf.add_var_binding(fname, ft);
                                }
                            }
                        }
                        if !fc.goto_next_sibling() {
                            break;
                        }
                    }
                }

                // Embedded struct type (anonymous field) -> InheritsFrom
                // (Named struct fields are not emitted as Member nodes, matching C# GoFileParser.)
                if !has_named_field
                    && let Some(ft) = field_type {
                        let clean = strip_go_type_decorations(ft);
                        if !clean.is_empty() {
                            let (qual, base_name) = split_dot(clean);
                            let mut uref = UnresolvedRef::new(
                                struct_id,
                                base_name,
                                RelationshipKind::InheritsFrom,
                            )
                            .with_line(sline);
                            if let Some(q) = qual {
                                uref = uref.with_qualifier(q);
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

    pub(super) fn extract_interface_members(
        &mut self,
        iface_node: Node<'_>,
        iface_id: &str,
        _iface_name: &str,
    ) {
        let src = self.ctx.source;
        let mut cursor = iface_node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let k = kinds();
        let mut iface_methods: Vec<serde_json::Value> = Vec::new();
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            // Interface method specs (`method_elem`) are not emitted as Function nodes (matching C# GoFileParser),
            // but we record their names on the interface node for implicit Go interface resolution.
            if cid == k.method_elem {
                if let Some(mname) = child_by_field_text(child, "name", src)
                    .or_else(|| {
                        first_child_of_kind_id(child, k.field_identifier)
                            .map(|n| node_text_trimmed(n, src))
                    })
                    && !mname.is_empty()
                {
                    iface_methods.push(serde_json::Value::String(mname.to_owned()));
                }
            } else if cid == k.type_elem || cid == k.type_identifier || cid == k.qualified_type {
                let embedded = strip_go_type_decorations(node_text_trimmed(child, src));
                if !embedded.is_empty() {
                    let (sline, _) = line_range(child);
                    let (qual, base_name) = split_dot(embedded);
                    let mut uref = UnresolvedRef::new(
                        iface_id,
                        base_name,
                        RelationshipKind::InheritsFrom,
                    )
                    .with_line(sline);
                    if let Some(q) = qual {
                        uref = uref.with_qualifier(q);
                    }
                    self.pf.add_unresolved(uref);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        if !iface_methods.is_empty()
            && let Some(inode) = self.pf.nodes.iter_mut().rev().find(|n| n.id == iface_id)
        {
            inode.set_prop("interface_methods", serde_json::Value::Array(iface_methods));
        }
    }

    pub(super) fn visit_function(&mut self, node: Node<'_>, parent_id: &str) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let start_col = (node.start_position().column as u32).saturating_add(1);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let id = self.unique_fn_id(ids::function_id(self.ctx.file_path, name));
        let body_opt = node.child_by_field_name("body");
        let uast_scope_res = body_opt.map(|body| {
            self.uast_arena.clear();
            let uast_root = uast::convert_go_body_to_uast(&mut self.uast_arena, body, src);
            ce_uast::enricher::analyze_function_body_scopes(&self.uast_arena, uast_root, src)
        });
        let cc = uast_scope_res
            .as_ref()
            .map(|r| r.metrics.cyclomatic_complexity)
            .unwrap_or(1);
        let is_go_test = is_go_test_function(name);
        let fn_is_test = self.is_test || is_go_test;
        let fn_symbol = qualify_pkg(self.package_name, name);

        let mut extracted = ExtractedNode::new(&id, NodeKind::Function, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("go")
            .with_symbol(&fn_symbol)
            .with_visibility(go_visibility(name))
            .with_line_range(start_line, end_line)
            .with_prop("start_col", start_col)
            .with_prop("end_col", end_col)
            .with_complexity(cc)
            .with_prop("is_method", false)
            .with_prop("is_test", fn_is_test);
        if is_go_test {
            extracted.set_prop("test_framework", "go-test");
        }
        if let Some(ref scope_res) = uast_scope_res {
            ce_parsers_shared::apply_uast_scope_metrics(&mut extracted, &scope_res.metrics);
        }

        let params = node.child_by_field_name("parameters");
        if let Some(pnode) = params {
            extracted.set_prop("parameter_count", count_go_params(pnode));
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &id, RelationshipKind::Contains));

        if let Some(pnode) = params {
            let body_text = node
                .child_by_field_name("body")
                .map(|b| node_text_trimmed(b, src))
                .unwrap_or("");
            self.emit_go_parameters(pnode, body_text, &id, &fn_symbol, fn_is_test);
        }
        if let Some(res_node) = node.child_by_field_name("result") {
            let res_text = node_text_trimmed(res_node, src);
            emit_go_type_uses(self.pf, &id, res_text, start_line);
        }

        if name == "main" && !fn_is_test {
            let proj = self.ctx.project_name.unwrap_or("default");
            let norm_fp = self.ctx.file_path.replace('\\', "/");
            let ep_label = norm_fp
                .rsplit_once('/')
                .map(|(dir, _)| dir.rsplit('/').next().unwrap_or(""))
                .filter(|seg| !seg.is_empty() && *seg != "." && *seg != "src")
                .unwrap_or("main");
            let ep_id = self.unique_id(
                ids::entrypoint_id(proj, "main-method", ep_label),
                start_line,
            );
            self.pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, ep_label)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("go")
                    .with_prop("entry_type", "main-method")
                    .with_prop("start_col", start_col)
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

        if !fn_is_test
            && let Some(ref scope_res) = uast_scope_res
        {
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
            self.visit_children(body, &id, Some(&id), fn_is_test);
        }
    }

    pub(super) fn visit_method(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let recv_type = node
            .child_by_field_name("receiver")
            .and_then(|r| extract_go_receiver_type(r, src));

        let qualified = match recv_type {
            Some(rt) => {
                let mut s = String::with_capacity(rt.len() + 1 + name.len());
                s.push_str(rt);
                s.push('.');
                s.push_str(name);
                s
            }
            None => name.to_owned(),
        };

        let start_col = (node.start_position().column as u32).saturating_add(1);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let id = self.unique_fn_id(ids::function_id(self.ctx.file_path, name));
        let body_opt = node.child_by_field_name("body");
        let uast_scope_res = body_opt.map(|body| {
            self.uast_arena.clear();
            let uast_root = uast::convert_go_body_to_uast(&mut self.uast_arena, body, src);
            ce_uast::enricher::analyze_function_body_scopes(&self.uast_arena, uast_root, src)
        });
        let cc = uast_scope_res
            .as_ref()
            .map(|r| r.metrics.cyclomatic_complexity)
            .unwrap_or(1);
        let fn_is_test = self.is_test || is_go_test_function(name);

        let mut extracted = ExtractedNode::new(&id, NodeKind::Function, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("go")
            .with_symbol(&qualified)
            .with_visibility(go_visibility(name))
            .with_line_range(start_line, end_line)
            .with_prop("start_col", start_col)
            .with_prop("end_col", end_col)
            .with_complexity(cc)
            .with_prop("is_method", true)
            .with_prop("is_test", fn_is_test);
        if let Some(ref scope_res) = uast_scope_res {
            ce_parsers_shared::apply_uast_scope_metrics(&mut extracted, &scope_res.metrics);
        }

        if let Some(rt) = recv_type {
            extracted.set_prop("receiver_type", rt);
        }
        let params = node.child_by_field_name("parameters");
        if let Some(pnode) = params {
            extracted.set_prop("parameter_count", count_go_params(pnode));
        }

        self.pf.add_node(extracted);

        if let Some(rt) = recv_type {
            if let Some(type_id) = self.local_types.get(rt) {
                self.pf.add_edge(ExtractedEdge::new(
                    type_id,
                    &id,
                    RelationshipKind::HasMethod,
                ));
            } else {
                self.pf.add_edge(ExtractedEdge::new(
                    self.file_id,
                    &id,
                    RelationshipKind::Contains,
                ));
                self.pf.add_unresolved(
                    UnresolvedRef::new(&id, rt, RelationshipKind::BelongsTo).with_line(start_line),
                );
            }
        } else {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &id,
                RelationshipKind::Contains,
            ));
        }

        if let Some(pnode) = params {
            // Detect Go gRPC server methods (`GrpcGoLibraryParser.cs`):
            // exported method returning `error` and taking `(ctx context.Context, req *pb.*Request|*Query|*Empty)`
            // or a `*Server` stream / `HealthCheckRequest`.
            let res_has_error = node
                .child_by_field_name("result")
                .is_none_or(|r| node_text_trimmed(r, src).contains("error"));
            if !fn_is_test
                && res_has_error
                && name.chars().next().is_some_and(char::is_uppercase)
                && let Some(rt) = recv_type
                && !rt.starts_with("Unimplemented")
                && !rt.ends_with("Client")
                && let Some(svc_name) = infer_go_grpc_service_name(pnode, rt, src)
            {
                let route = format!("/{svc_name}/{name}");
                let ep_name = format!("RPC:{route}");
                let proj = self.ctx.project_name.unwrap_or("default");
                let ep_id = ids::endpoint_id(proj, "RPC", &route);
                self.pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, &ep_name)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_language("go")
                        .with_line_range(start_line, end_line)
                        .with_prop("http_method", "RPC")
                        .with_prop("route", route.as_str())
                        .with_prop("framework", "grpc")
                        .with_prop("protocol", "gRPC"),
                );
                self.pf.add_edge(ExtractedEdge::new(
                    &id,
                    &ep_id,
                    RelationshipKind::Exposes,
                ));
            }

            let body_text = node
                .child_by_field_name("body")
                .map(|b| node_text_trimmed(b, src))
                .unwrap_or("");
            self.emit_go_parameters(pnode, body_text, &id, &qualified, fn_is_test);
        }
        if let Some(res_node) = node.child_by_field_name("result") {
            let res_text = node_text_trimmed(res_node, src);
            emit_go_type_uses(self.pf, &id, res_text, start_line);
        }

        // GORM / Beego ORM `func (User) TableName() string { return "users" }`
        if name == "TableName" && !fn_is_test
            && let (Some(rt), Some(body)) = (recv_type, node.child_by_field_name("body"))
                && let Some(table_name) = extract_returned_string_literal(body, src) {
                    let tid = ids::table_id(table_name);
                    self.pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, table_name)
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path),
                    );
                    if let Some(type_id) = self.local_types.get(rt) {
                        self.pf.add_edge(ExtractedEdge::new(
                            type_id,
                            &tid,
                            RelationshipKind::PersistedIn,
                        ));
                    }
                }

        if !fn_is_test
            && let Some(ref scope_res) = uast_scope_res
        {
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
            self.visit_children(body, &id, Some(&id), fn_is_test);
        }
    }

    pub(super) fn emit_go_parameters(
        &mut self,
        params: Node<'_>,
        body_text: &str,
        fn_id: &str,
        fn_symbol: &str,
        is_test: bool,
    ) {
        let src = self.ctx.source;
        let has_sink = !is_test
            && !body_text.is_empty()
            && (body_text.contains(".Query")
                || body_text.contains(".Exec")
                || body_text.contains(".Get(")
                || body_text.contains(".Post(")
                || body_text.contains(".Put(")
                || body_text.contains(".Delete(")
                || body_text.contains(".Do(")
                || body_text.contains(".Publish(")
                || body_text.contains(".Send(")
                || body_text.contains("ReadFile(")
                || body_text.contains("WriteFile("));

        let mut index = 0usize;
        let mut cursor = params.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let k = kinds();
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.parameter_declaration || cid == k.variadic_parameter_declaration {
                let (pline, _) = start_position_1based(child);
                let data_type = child
                    .child_by_field_name("type")
                    .map(|t| node_text_trimmed(t, src));

                if let Some(dt) = data_type {
                    emit_go_type_uses(self.pf, fn_id, dt, pline);
                }

                let mut names: Vec<&str> = Vec::new();
                let mut pc = child.walk();
                if pc.goto_first_child() {
                    loop {
                        let pchild = pc.node();
                        if pchild.kind_id() == k.identifier {
                            let n = node_text_trimmed(pchild, src);
                            if !n.is_empty() {
                                names.push(n);
                            }
                        }
                        if !pc.goto_next_sibling() {
                            break;
                        }
                    }
                }

                if names.is_empty() {
                    index += 1;
                } else {
                    for pname in names {
                        if pname != "_"
                            && let Some(dt) = data_type
                            && !dt.is_empty()
                        {
                            self.pf.add_var_binding(pname, dt);
                        }
                        if !is_test && pname != "_" {
                            self.pf.fn_params.push(ce_parsers_shared::FnParamSignal {
                                fn_id: fn_id.to_owned(),
                                file_path: self.ctx.file_path.to_owned(),
                                language: "go".to_owned(),
                                index,
                                name: pname.to_owned(),
                                data_type: data_type.unwrap_or("").to_owned(),
                                line: pline,
                                is_test,
                                nature: None,
                                sink_callee: None,
                            });
                        }
                        let _ = (has_sink, fn_symbol, body_text);
                        index += 1;
                    }
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn visit_call(&mut self, node: Node<'_>, caller_id: &str, in_test: bool) {
        let src = self.ctx.source;
        let Some(func) = node.child_by_field_name("function") else {
            return;
        };
        let (line, col) = start_position_1based(node);
        let full_callee = node_text_trimmed(func, src);

        let k = kinds();
        let fid = func.kind_id();
        let (receiver, method) = if fid == k.identifier {
            let callee = full_callee;
            if !callee.is_empty() {
                self.pf.add_unresolved(
                    UnresolvedRef::new(caller_id, callee, RelationshipKind::Calls)
                        .with_line(line),
                );
            }
            ("", callee)
        } else if fid == k.selector_expression {
            let field = func
                .child_by_field_name("field")
                .map(|n| node_text_trimmed(n, src))
                .unwrap_or("");
            let operand = func
                .child_by_field_name("operand")
                .map(|n| node_text_trimmed(n, src))
                .unwrap_or("");
            if !field.is_empty() {
                let mut uref = UnresolvedRef::new(caller_id, field, RelationshipKind::Calls)
                    .with_line(line);
                if !operand.is_empty() {
                    uref = uref.with_qualifier(operand);
                }
                self.pf.add_unresolved(uref);

                // Skip outbound http.Get/Post/Head/PostForm from inbound route heuristic
                if !(operand == "http" && !matches!(field, "Handle" | "HandleFunc")) {
                    self.try_extract_http_route(node, field);
                }
            }
            (operand, field)
        } else {
            ("", "")
        };

        // Collect CallArgs and emit CallLiteral nodes for literal arguments
        let mut call_args: Vec<CallArg<'a>> = Vec::new();
        if let Some(args_node) = node.child_by_field_name("arguments") {
            let mut arg_index = 0usize;
            let mut cursor = args_node.walk();
            if cursor.goto_first_child() {
                loop {
                    let child = cursor.node();
                    if child.is_named() {
                        let raw = node_text_trimmed(child, src);
                        let cid = child.kind_id();
                        let (string_value, is_numeric) =
                            if cid == k.interpreted_string_literal || cid == k.raw_string_literal {
                                let unquoted = unquote_go_string(raw);
                                let (aline, acol) = start_position_1based(child);
                                let callee_name = if !method.is_empty() { method } else { full_callee };
                                if !in_test && !callee_name.is_empty() && !unquoted.trim().is_empty() {
                                    emit_call_literal_node(
                                        self.pf,
                                        self.ctx.file_path,
                                        caller_id,
                                        callee_name,
                                        &unquoted,
                                        false,
                                        arg_index,
                                        aline,
                                        acol,
                                        false,
                                        in_test,
                                    );
                                }
                                (Some(unquoted), false)
                            } else if cid == k.int_literal || cid == k.float_literal {
                                // C# only materializes string CallLiterals (and skips test files).
                                (None, true)
                            } else {
                                (resolve_go_arg_string(child, raw, src), false)
                            };

                        let (aline, acol) = start_position_1based(child);
                        self.pf.record_call_slice(
                            caller_id,
                            full_callee,
                            method,
                            arg_index as u32,
                            raw,
                            aline,
                            acol,
                            in_test,
                        );
                        if call_args.len() < MAX_CALL_SITE_ARGS {
                            call_args.push(CallArg {
                                raw,
                                string_value,
                                is_numeric,
                            });
                        }
                        arg_index += 1;
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }

        if !method.is_empty() {
            self.calls.push(CallSite {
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

    pub(super) fn try_extract_http_route(&mut self, call_node: Node<'_>, method_name: &str) {
        let src = self.ctx.source;
        let http_method = match method_name {
            "HandleFunc" | "Handle" | "Any" => "ANY",
            "GET" | "Get" => "GET",
            "POST" | "Post" => "POST",
            "PUT" | "Put" => "PUT",
            "DELETE" | "Delete" => "DELETE",
            "PATCH" | "Patch" => "PATCH",
            "OPTIONS" | "Options" => "OPTIONS",
            "HEAD" | "Head" => "HEAD",
            _ => return,
        };

        let Some(args) = call_node.child_by_field_name("arguments") else {
            return;
        };

        let mut route_arg: Option<&str> = None;
        let mut handler_arg: Option<&str> = None;
        let mut arg_index = 0usize;

        let k = kinds();
        let mut cursor = args.walk();
        if cursor.goto_first_child() {
            loop {
                let child = cursor.node();
                if child.is_named() {
                    let cid = child.kind_id();
                    if arg_index == 0 {
                        if cid == k.interpreted_string_literal || cid == k.raw_string_literal {
                            let s = node_text_trimmed(child, src)
                                .trim_matches(|c| c == '"' || c == '`');
                            if s.starts_with('/') || s.contains(" /") {
                                route_arg = Some(s);
                            }
                        }
                    } else if arg_index == 1 {
                        let txt = node_text_trimmed(child, src);
                        if cid == k.identifier || cid == k.selector_expression {
                            handler_arg = Some(txt);
                        }
                    }
                    arg_index += 1;
                }
                if !cursor.goto_next_sibling() {
                    break;
                }
            }
        }

        let Some(raw_route) = route_arg else {
            return;
        };

        // Go 1.22 net/http pattern: "GET /users/{id}"
        let (final_method, final_route) = if http_method == "ANY" {
            if let Some((m, r)) = raw_route.split_once(' ') {
                if matches!(
                    m,
                    "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS"
                ) && r.starts_with('/')
                {
                    (m, r.trim())
                } else {
                    (http_method, raw_route)
                }
            } else {
                (http_method, raw_route)
            }
        } else {
            (http_method, raw_route)
        };

        let (start_line, end_line) = line_range(call_node);
        let proj = self.ctx.project_name.or(self.ctx.project_id).unwrap_or("default");
        let ep_id = self.unique_id(ids::endpoint_id(proj, final_method, final_route), start_line);
        let mut ep_name = String::with_capacity(final_method.len() + 1 + final_route.len());
        ep_name.push_str(final_method);
        ep_name.push(':');
        ep_name.push_str(final_route);

        self.pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("go")
                .with_line_range(start_line, end_line)
                .with_prop("protocol", "REST")
                .with_prop("http_method", final_method)
                .with_prop("route", final_route),
        );
        self.pf.add_edge(ExtractedEdge::new(
            self.file_id,
            &ep_id,
            RelationshipKind::ExposesEndpoint,
        ));

        if let Some(handler) = handler_arg {
            let (qual, hname) = split_dot(handler);
            let mut uref =
                UnresolvedRef::new(&ep_id, hname, RelationshipKind::ImplementedBy)
                    .with_line(start_line);
            if let Some(q) = qual {
                uref = uref.with_qualifier(q);
            }
            self.pf.add_unresolved(uref);
        }
    }
}

/// Emits `Function -[:USES_TYPE]-> Type` unresolved references for non-builtin Go type tokens
/// in parameter and return type annotations (mirroring C# `GoFileVisitor.Bindings.cs`).
fn emit_go_type_uses(pf: &mut ParsedFile, fn_id: &str, raw_type: &str, line: u32) {
    let bytes = raw_type.as_bytes();
    let mut i = 0usize;
    let mut seen: Vec<&str> = Vec::new();
    while i < bytes.len() {
        while i < bytes.len() && !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
        {
            i += 1;
        }
        let token = raw_type[start..i].trim_end_matches('.');
        let short = token.rsplit('.').next().unwrap_or(token);
        if short.len() <= 1 || is_go_builtin_type(short) {
            continue;
        }
        if !seen.contains(&short) {
            seen.push(short);
            pf.add_unresolved(
                UnresolvedRef::new(fn_id, short, RelationshipKind::UsesType).with_line(line),
            );
        }
    }
}

#[inline]
fn is_go_builtin_type(tok: &str) -> bool {
    matches!(
        tok,
        "bool"
            | "byte"
            | "complex64"
            | "complex128"
            | "error"
            | "float32"
            | "float64"
            | "int"
            | "int8"
            | "int16"
            | "int32"
            | "int64"
            | "rune"
            | "string"
            | "uint"
            | "uint8"
            | "uint16"
            | "uint32"
            | "uint64"
            | "uintptr"
            | "any"
            | "comparable"
            | "func"
            | "chan"
            | "map"
            | "struct"
            | "interface"
    )
}

const GENERIC_GO_GRPC_RECEIVERS: &[&str] = &[
    "grpcserver",
    "server",
    "service",
    "handler",
];

const GO_GRPC_PROTO_PKG_SUFFIXES: &[&str] = &[
    "pb",
    "pkg",
    "v1",
    "v2",
    "v3",
    "alpha",
    "beta",
];

fn infer_go_grpc_service_name(params: Node<'_>, recv_type: &str, src: &str) -> Option<String> {
    let k = kinds();
    let mut param_types: Vec<&str> = Vec::new();
    let mut cursor = params.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            if child.kind_id() == k.parameter_declaration {
                let ty = child
                    .child_by_field_name("type")
                    .map(|t| node_text_trimmed(t, src))
                    .unwrap_or_else(|| node_text_trimmed(child, src));
                param_types.push(ty);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    if param_types.is_empty() {
        return None;
    }
    if param_types
        .iter()
        .any(|p| p.contains("HealthCheckRequest") || p.contains("Health_WatchServer"))
    {
        return Some("Health".to_owned());
    }
    for pt in &param_types {
        let clean_pt = pt.trim_start_matches(['*', '&']);
        let short_pt = clean_pt.rsplit('.').next().unwrap_or(clean_pt);
        if let Some((svc_prefix, _)) = short_pt.split_once('_')
            && short_pt.ends_with("Server")
            && !svc_prefix.is_empty()
        {
            return Some(clean_go_grpc_service_name(svc_prefix));
        }
    }
    if param_types.len() >= 2
        && (param_types[0].to_ascii_lowercase().contains("context"))
    {
        let raw_req = param_types[1].trim_start_matches(['*', '&']);
        let raw_lower = raw_req.to_ascii_lowercase();
        if raw_lower.ends_with("request")
            || raw_lower.ends_with("query")
            || raw_lower.contains("empty")
        {
            let is_generic_recv = recv_type.is_empty()
                || GENERIC_GO_GRPC_RECEIVERS
                    .iter()
                    .any(|g| recv_type.eq_ignore_ascii_case(g));
            let (req_pkg, req_short) = raw_req.split_once('.').unwrap_or(("", raw_req));
            if !req_pkg.is_empty() && is_generic_recv {
                return Some(clean_go_grpc_service_name(req_pkg));
            } else if !is_generic_recv {
                return Some(clean_go_grpc_service_name(recv_type));
            } else {
                let stem = req_short
                    .strip_suffix("Request")
                    .or_else(|| req_short.strip_suffix("Query"))
                    .unwrap_or(req_short);
                return Some(clean_go_grpc_service_name(stem));
            }
        }
    }
    None
}

fn clean_go_grpc_service_name(raw: &str) -> String {
    let mut s = raw
        .trim()
        .trim_start_matches(['*', '&'])
        .rsplit('.')
        .next()
        .unwrap_or(raw);
    for suf in ["Server", "Handler"] {
        if let Some(stripped) = s.strip_suffix(suf)
            && !stripped.is_empty()
        {
            s = stripped;
        }
    }
    loop {
        let mut trimmed_any = false;
        for suf in GO_GRPC_PROTO_PKG_SUFFIXES {
            if s.len() > suf.len()
                && s[s.len() - suf.len()..].eq_ignore_ascii_case(suf)
            {
                s = s[..s.len() - suf.len()].trim_end_matches('_');
                trimmed_any = true;
            }
        }
        if !trimmed_any {
            break;
        }
    }
    s = s.trim_end_matches('_');
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return "Service".to_owned();
    };
    let cap = format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
    if cap.to_ascii_lowercase().ends_with("service") {
        cap
    } else {
        format!("{cap}Service")
    }
}

fn extract_go_event_type_tag(tag_raw: &str) -> Option<&str> {
    let inner = tag_raw.trim_matches('`');
    let idx = inner.find("event_type:\"")?;
    let after = &inner[idx + "event_type:\"".len()..];
    let end = after.find('"')?;
    let val = after[..end].trim();
    (!val.is_empty()).then_some(val)
}

fn resolve_go_arg_string(node: Node<'_>, raw: &str, src: &str) -> Option<String> {
    let k = kinds();
    let cid = node.kind_id();
    if cid == k.interpreted_string_literal || cid == k.raw_string_literal {
        return Some(unquote_go_string(raw));
    }
    if cid == k.call_expression {
        let fn_txt = node
            .child_by_field_name("function")
            .map(|f| node_text_trimmed(f, src))
            .unwrap_or("");
        if fn_txt.eq_ignore_ascii_case("fmt.Sprintf")
            && let Some(args) = node.child_by_field_name("arguments")
            && let Some(first_arg) = args.named_child(0)
        {
            let fmt_str = resolve_go_arg_string(first_arg, node_text_trimmed(first_arg, src), src)?;
            return Some(replace_go_printf_verbs(&fmt_str));
        }
        return None;
    }
    if cid == k.identifier && !raw.is_empty() && raw != "ctx" {
        let mut cur_opt = node.parent();
        let mut steps = 0usize;
        while let Some(cur) = cur_opt {
            steps += 1;
            if steps > 40 {
                break;
            }
            if cur.kind_id() == k.block || cur.parent().is_none() {
                let mut cursor = cur.walk();
                if cursor.goto_first_child() {
                    loop {
                        let stmt = cursor.node();
                        if stmt.start_byte() >= node.start_byte() {
                            break;
                        }
                        if stmt.kind_id() == k.short_var_declaration {
                            let left = stmt
                                .child_by_field_name("left")
                                .map(|l| node_text_trimmed(l, src))
                                .unwrap_or("");
                            if (left == raw || left.split(',').any(|p| p.trim() == raw))
                                && let Some(right) = stmt.child_by_field_name("right")
                            {
                                let val_node = right.named_child(0).unwrap_or(right);
                                if let Some(s) = resolve_go_arg_string(
                                    val_node,
                                    node_text_trimmed(val_node, src),
                                    src,
                                ) {
                                    return Some(s);
                                }
                            }
                        }
                        if !cursor.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            cur_opt = cur.parent();
        }
    }
    None
}

fn replace_go_printf_verbs(fmt_str: &str) -> String {
    let mut out = String::with_capacity(fmt_str.len());
    let bytes = fmt_str.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'%' {
                out.push('%');
                i += 2;
                continue;
            }
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || matches!(bytes[j], b'+' | b'-' | b'.' | b'#')) {
                j += 1;
            }
            if j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                out.push('*');
                i = j + 1;
                continue;
            }
        }
        let ch = fmt_str[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
