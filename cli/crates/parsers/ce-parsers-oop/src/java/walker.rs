use super::*;

impl<'a, 'pf> JavaWalkState<'a, 'pf> {
    pub(super) fn extract_type_refs(
        &mut self,
        container: Node<'_>,
        from_id: &str,
        owner_type_name: &'a str,
        rel_kind: RelationshipKind,
        line: u32,
        is_test: bool,
    ) {
        let src = self.ctx.source;
        let k = kinds();
        let mut stack = vec![container];
        while let Some(cur) = stack.pop() {
            let cid = cur.kind_id();
            if cid == k.type_identifier || cid == k.scoped_type_identifier {
                let raw_full = node_text_trimmed(cur, src);
                let raw = strip_java_generics(raw_full);
                if !raw.is_empty() {
                    let (q, tname) = split_dot(raw);
                    let mut uref = UnresolvedRef::new(from_id, tname, rel_kind).with_line(line);
                    if let Some(q) = q {
                        uref = uref.with_qualifier(q);
                    }
                    self.pf.add_unresolved(uref);
                    self.semantics.base_types.push(BaseTypeSite {
                        type_id: from_id.to_owned(),
                        type_name: owner_type_name,
                        base_raw: raw_full,
                        base_simple: tname,
                        line,
                        is_test,
                    });
                }
            } else if cid == k.generic_type {
                let raw_full = node_text_trimmed(cur, src);
                let mut gc = cur.walk();
                if gc.goto_first_child() {
                    let first = gc.node();
                    let fid = first.kind_id();
                    if fid == k.type_identifier || fid == k.scoped_type_identifier {
                        let raw = node_text_trimmed(first, src);
                        if !raw.is_empty() {
                            let (q, tname) = split_dot(raw);
                            let mut uref =
                                UnresolvedRef::new(from_id, tname, rel_kind).with_line(line);
                            if let Some(q) = q {
                                uref = uref.with_qualifier(q);
                            }
                            self.pf.add_unresolved(uref);
                            self.semantics.base_types.push(BaseTypeSite {
                                type_id: from_id.to_owned(),
                                type_name: owner_type_name,
                                base_raw: raw_full,
                                base_simple: tname,
                                line,
                                is_test,
                            });
                        }
                    }
                }
            } else {
                let mut cursor = cur.walk();
                if cursor.goto_first_child() {
                    let mut children = Vec::new();
                    loop {
                        children.push(cursor.node());
                        if !cursor.goto_next_sibling() {
                            break;
                        }
                    }
                    for c in children.into_iter().rev() {
                        stack.push(c);
                    }
                }
            }
        }
    }

    pub(super) fn visit_method(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        is_constructor: bool,
        in_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (start_line, end_line) = line_range(node);
        let qualified = join_java_name(enclosing_type, name);
        let id = self.unique_id(ids::function_id(self.ctx.file_path, name), start_line);
        let body_opt = node.child_by_field_name("body");
        let uast_scope_res = body_opt.map(|body| {
            self.uast_arena.clear();
            let uast_root = uast::convert_java_body_to_uast(&mut self.uast_arena, body, src);
            ce_uast::enricher::analyze_function_body_scopes(&self.uast_arena, uast_root, src)
        });
        let cc = uast_scope_res
            .as_ref()
            .map(|r| r.metrics.cyclomatic_complexity)
            .unwrap_or(1);
        let mod_info = inspect_java_modifiers(
            node,
            src,
            parent_id,
            &id,
            name,
            false,
            &mut self.semantics.decorators,
        );
        let method_is_test = in_test || mod_info.is_test_method;

        let mut extracted = ExtractedNode::new(&id, NodeKind::Function, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("java")
            .with_symbol(&qualified)
            .with_visibility(mod_info.visibility)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_complexity(cc)
            .with_prop("is_method", true)
            .with_prop("is_constructor", is_constructor)
            .with_prop("is_test", method_is_test);
        if mod_info.is_test_method {
            extracted.set_prop("test_framework", "junit");
        }
        if let Some(ref scope_res) = uast_scope_res {
            ce_parsers_shared::apply_uast_scope_metrics(&mut extracted, &scope_res.metrics);
        }

        let params_node = node.child_by_field_name("parameters");
        if let Some(params) = params_node {
            extracted.set_prop("parameter_count", count_java_params(params));
        }
        if !mod_info.annotations.is_empty() {
            extracted.set_prop("annotations", mod_info.annotations.clone());
        }

        self.pf.add_node(extracted);
        let rel = if enclosing_type.is_some() {
            RelationshipKind::HasMethod
        } else {
            RelationshipKind::Contains
        };
        self.pf.add_edge(ExtractedEdge::new(parent_id, &id, rel));

        // Record parameter type bindings and emit sink-scoped Parameter nodes
        if let Some(params) = params_node {
            let body_text = body_opt
                .map(|b| node_text_trimmed(b, src))
                .unwrap_or("");
            self.emit_java_parameters(params, body_text, &id, name, method_is_test);
        }

        // `public static void main` entrypoint
        if !is_constructor && name == "main" && mod_info.is_static {
            self.emit_entrypoint(
                "main-method",
                enclosing_type.unwrap_or("main"),
                "main",
                &id,
                start_line,
                end_line,
            );
        }

        if let Some(ref scope_res) = uast_scope_res {
            emit_uast_scopes(
                self.pf,
                self.ctx.file_path,
                &id,
                &scope_res.scopes,
                method_is_test,
                &mut self.seen_scope_ids,
            );
        }

        if let Some(body) = body_opt {
            self.visit_children(
                body,
                &id,
                enclosing_type,
                Some(&id),
                method_is_test,
            );
        }
    }

    pub(super) fn emit_java_parameters(
        &mut self,
        params_node: Node<'_>,
        body_text: &str,
        fn_id: &str,
        fn_name: &str,
        is_test: bool,
    ) {
        let src = self.ctx.source;
        let k = kinds();
        let has_sink = !is_test
            && !body_text.is_empty()
            && (body_text.contains(".execute")
                || body_text.contains(".query")
                || body_text.contains(".createQuery")
                || body_text.contains(".createNativeQuery")
                || body_text.contains(".getForObject")
                || body_text.contains(".postForObject")
                || body_text.contains(".exchange(")
                || body_text.contains(".send(")
                || body_text.contains(".publish(")
                || body_text.contains(".convertAndSend(")
                || body_text.contains(".uri("));
        let mut cursor = params_node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        let mut index = 0usize;
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.formal_parameter {
                let pname = child_by_field_text(child, "name", src);
                let ptype = child_by_field_text(child, "type", src);
                if let Some(pname) = pname {
                    if let Some(pt) = ptype
                        && !pt.is_empty()
                    {
                        self.pf.add_var_binding(pname, pt);
                    }
                    if !is_test {
                        let (line, _) = start_position_1based(child);
                        self.pf.fn_params.push(ce_parsers_shared::FnParamSignal {
                            fn_id: fn_id.to_owned(),
                            file_path: self.ctx.file_path.to_owned(),
                            language: "java".to_owned(),
                            index,
                            name: pname.to_owned(),
                            data_type: ptype.unwrap_or("").to_owned(),
                            line,
                            is_test,
                            nature: None,
                            sink_callee: None,
                        });
                    }
                    let _ = (has_sink, fn_name, body_text);
                    index += 1;
                }
            } else if cid == k.spread_parameter {
                let mut ptype: Option<&str> = None;
                let mut pname: Option<&str> = None;
                let mut sc = child.walk();
                if sc.goto_first_child() {
                    loop {
                        let part = sc.node();
                        let pid = part.kind_id();
                        if pid == k.variable_declarator {
                            pname = child_by_field_text(part, "name", src);
                        } else if pid != k.modifiers && ptype.is_none() && part.is_named() {
                            ptype = Some(node_text_trimmed(part, src));
                        }
                        if !sc.goto_next_sibling() {
                            break;
                        }
                    }
                }
                if let Some(pname) = pname {
                    if let Some(pt) = ptype
                        && !pt.is_empty()
                    {
                        self.pf.add_var_binding(pname, pt);
                    }
                    if !is_test {
                        let (line, _) = start_position_1based(child);
                        self.pf.fn_params.push(ce_parsers_shared::FnParamSignal {
                            fn_id: fn_id.to_owned(),
                            file_path: self.ctx.file_path.to_owned(),
                            language: "java".to_owned(),
                            index,
                            name: pname.to_owned(),
                            data_type: ptype.unwrap_or("").to_owned(),
                            line,
                            is_test,
                            nature: None,
                            sink_callee: None,
                        });
                    }
                    let _ = (has_sink, fn_name, body_text);
                    index += 1;
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn emit_entrypoint(
        &mut self,
        kind: &str,
        target: &str,
        label: &str,
        fn_id: &str,
        start_line: u32,
        end_line: u32,
    ) {
        if self.is_test && kind == "main" {
            return;
        }
        let ep_id = self.unique_id(ids::entrypoint_id(self.project_key, kind, target), start_line);
        self.pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, label)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_language("java")
                .with_line_range(start_line, end_line)
                .with_prop("entrypoint_kind", kind),
        );
        self.pf.add_edge(ExtractedEdge::new(
            self.file_id,
            &ep_id,
            RelationshipKind::HasEntrypoint,
        ));
        self.pf.add_edge(ExtractedEdge::new(
            &ep_id,
            fn_id,
            RelationshipKind::ImplementedBy,
        ));
    }

    pub(super) fn visit_field(&mut self, node: Node<'_>, parent_id: &str, enclosing_type: Option<&str>) {
        let src = self.ctx.source;
        let field_type = child_by_field_text(node, "type", src);
        let mod_info = inspect_java_modifiers(
            node,
            src,
            parent_id,
            parent_id,
            field_type.unwrap_or(""),
            false,
            &mut self.semantics.decorators,
        );

        let mod_text = first_child_of_kind_id(node, kinds().modifiers)
            .map(|m| node_text_trimmed(m, src))
            .unwrap_or("");
        let is_static = mod_text.split_whitespace().any(|w| w == "static");
        let is_final = mod_text.split_whitespace().any(|w| w == "final");

        let var_decl_id = kinds().variable_declarator;
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let child = cursor.node();
            if child.kind_id() == var_decl_id
                && let Some(fname) = child_by_field_text(child, "name", src) {
                    let (vstart_line, vend_line) = line_range(child);
                    let qual = join_java_name(enclosing_type, fname);
                    let mid = self.unique_member_id(ids::member_id(self.ctx.file_path, fname), vstart_line);
                    let init_text = child
                        .child_by_field_name("value")
                        .map(|v| ce_parsers_shared::bounded_initializer_text(node_text_trimmed(v, src), 512))
                        .unwrap_or_default();
                    let var_type = ce_parsers_shared::classify_raw_variable(
                        fname, &init_text, "class", is_final,
                    )
                    .unwrap_or_else(|| "field".to_owned());
                    let mut member = ExtractedNode::new(&mid, NodeKind::Member, fname)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_language("java")
                        .with_symbol(&qual)
                        .with_visibility(mod_info.visibility)
                        .with_line_range(vstart_line, vend_line)
                        .with_prop("start_col", (child.start_position().column as u32).saturating_add(1))
                        .with_prop("end_col", (child.end_position().column as u32).saturating_add(1))
                        .with_prop("kind", "variable")
                        .with_prop("variable_type", var_type)
                        .with_prop("initializer_expression", init_text)
                        .with_prop("is_constant", is_final);
                    if is_static {
                        member.set_prop("is_static", true);
                    }
                    if !mod_info.annotations.is_empty() {
                        member.set_prop("attributes", mod_info.annotations.join(", "));
                    }
                    self.pf.add_node(member);
                    self.pf.add_edge(ExtractedEdge::new(
                        parent_id,
                        &mid,
                        RelationshipKind::HasMember,
                    ));
                }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn visit_method_invocation(&mut self, node: Node<'_>, caller_id: &str, in_test: bool) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let (line, col) = start_position_1based(node);
        let obj = child_by_field_text(node, "object", src);
        let mut uref = UnresolvedRef::new(caller_id, name, RelationshipKind::Calls).with_line(line);
        if let Some(o) = obj {
            uref = uref.with_qualifier(o);
        }
        self.pf.add_unresolved(uref);

        let receiver = obj.unwrap_or("");
        let args_node = node.child_by_field_name("arguments");
        let full_callee = match args_node {
            Some(an) if an.start_byte() > node.start_byte() => {
                src[node.start_byte()..an.start_byte()].trim()
            }
            _ => name,
        };

        let call_args = match args_node {
            Some(an) => self.extract_call_args_and_literals(an, caller_id, full_callee, in_test),
            None => Vec::new(),
        };

        if !self.is_test && !in_test {
            self.semantics.calls.push(CallSite {
                receiver,
                method: name,
                full_callee,
                args: call_args,
                line,
                col,
                enclosing_id: caller_id.to_owned(),
            });
        }
    }

    pub(super) fn visit_object_creation(&mut self, node: Node<'_>, caller_id: &str, in_test: bool) {
        let src = self.ctx.source;
        let Some(type_raw) = child_by_field_text(node, "type", src) else {
            return;
        };
        let clean = strip_java_generics(type_raw);
        if clean.is_empty() {
            return;
        }
        let (line, col) = start_position_1based(node);
        let (q, tname) = split_dot(clean);
        let mut uref =
            UnresolvedRef::new(caller_id, tname, RelationshipKind::Instantiates).with_line(line);
        if let Some(q) = q {
            uref = uref.with_qualifier(q);
        }
        self.pf.add_unresolved(uref);

        if let Some(an) = node.child_by_field_name("arguments") {
            let call_args = self.extract_call_args_and_literals(an, caller_id, clean, in_test);
            if !self.is_test && !in_test {
                self.semantics.calls.push(CallSite {
                    receiver: q.unwrap_or(""),
                    method: tname,
                    full_callee: clean,
                    args: call_args,
                    line,
                    col,
                    enclosing_id: caller_id.to_owned(),
                });
            }
        }
    }

    pub(super) fn extract_call_args_and_literals(
        &mut self,
        args_node: Node<'_>,
        caller_id: &str,
        callee: &str,
        in_test: bool,
    ) -> Vec<CallArg<'a>> {
        let src = self.ctx.source;
        let k = kinds();
        let mut out = Vec::new();
        let mut cursor = args_node.walk();
        if !cursor.goto_first_child() {
            return out;
        }
        let mut arg_index = 0usize;
        loop {
            let child = cursor.node();
            if child.is_named() {
                let raw = node_text_trimmed(child, src);
                let cid = child.kind_id();
                let (string_value, is_numeric) = if cid == k.string_literal {
                    (Some(unquote_java_string(raw)), false)
                } else if cid == k.character_literal {
                    (Some(raw.trim_matches('\'').to_owned()), false)
                } else if cid == k.decimal_integer_literal
                    || cid == k.hex_integer_literal
                    || cid == k.octal_integer_literal
                    || cid == k.binary_integer_literal
                    || cid == k.decimal_floating_point_literal
                    || cid == k.hex_floating_point_literal
                {
                    (None, true)
                } else {
                    (None, false)
                };

                let (lline, lcol) = start_position_1based(child);
                let method_short = callee.rsplit('.').next().unwrap_or(callee);
                self.pf.record_call_slice(
                    caller_id,
                    callee,
                    method_short,
                    arg_index as u32,
                    raw,
                    lline,
                    lcol,
                    in_test,
                );
                if let Some(ref val_str) = string_value
                    && !val_str.trim().is_empty()
                {
                    let dedup_key = format!("{lline}:{lcol}");
                    if self.seen_lit_ids.insert(dedup_key) {
                        emit_call_literal_node(
                            self.pf,
                            self.ctx.file_path,
                            caller_id,
                            callee,
                            val_str,
                            false,
                            arg_index,
                            lline,
                            lcol,
                            false,
                            in_test,
                        );
                    }
                }

                if out.len() < MAX_CALL_SITE_ARGS {
                    out.push(CallArg {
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
        out
    }
}
