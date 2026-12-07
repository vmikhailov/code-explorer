use super::*;

impl<'a, 'b> CSharpWalker<'a, 'b> {
    pub(super) fn handle_property(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        enclosing_is_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };

        let qualified_name = match enclosing_type {
            Some(enc) => {
                let mut s = String::with_capacity(enc.len() + 1 + name.len());
                s.push_str(enc);
                s.push('.');
                s.push_str(name);
                s
            }
            None => name.to_owned(),
        };

        let prop_id = ids::member_id(self.ctx.file_path, &qualified_name);
        let (start_line, end_line) = line_range(node);
        let (_, start_col) = start_position_1based(node);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let mods = collect_modifiers(node, src);
        let prop_type = child_by_field_text(node, "type", src).unwrap_or("");

        let mut extracted = ExtractedNode::new(&prop_id, NodeKind::Member, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("csharp")
            .with_symbol(&qualified_name)
            .with_visibility(mods.visibility)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", start_col)
            .with_prop("end_col", end_col)
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", end_line.saturating_sub(start_line).saturating_add(1))
            .with_prop("member_kind", "property")
            .with_prop("is_test", enclosing_is_test)
            .with_prop("is_static", mods.is_static);

        if !prop_type.is_empty() {
            extracted = extracted.with_prop("data_type", prop_type);
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &prop_id, RelationshipKind::Contains));

        // Record MemberTypeSite for declarative ORM/library extensions (e.g. EF Core DbSet<T>).
        if !prop_type.is_empty() {
            self.semantics.member_types.push(MemberTypeSite {
                parent_id: parent_id.to_owned(),
                member_id: prop_id,
                member_name: name,
                type_raw: prop_type,
                line: start_line,
            });
        }
    }

    pub(super) fn handle_field(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        is_event: bool,
        enclosing_is_test: bool,
    ) {
        let src = self.ctx.source;
        let (start_line, end_line) = line_range(node);
        let (_, start_col) = start_position_1based(node);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let mods = collect_modifiers(node, src);
        let member_kind = if is_event { "event" } else { "field" };

        // `event_declaration` has a direct `name` field; `field_declaration` and
        // `event_field_declaration` wrap a `variable_declaration` with `variable_declarator`s.
        if let Some(direct_name) = child_by_field_text(node, "name", src) {
            self.emit_field_member(
                direct_name,
                child_by_field_text(node, "type", src).unwrap_or(""),
                parent_id,
                enclosing_type,
                member_kind,
                &mods,
                start_line,
                end_line,
                start_col,
                end_col,
                enclosing_is_test,
            );
            return;
        }

        let k = kinds();
        if let Some(var_decl) = first_child_of_kind_id(node, k.variable_declaration) {
            let field_type = child_by_field_text(var_decl, "type", src).unwrap_or("");
            let mut cursor = var_decl.walk();
            if cursor.goto_first_child() {
                loop {
                    let child = cursor.node();
                    if child.kind_id() == k.variable_declarator {
                        let name = child_by_field_text(child, "name", src).or_else(|| {
                            first_child_of_kind_id(child, k.identifier)
                                .map(|n| node_text_trimmed(n, src))
                        });
                        if let Some(name) = name {
                            self.emit_field_member(
                                name,
                                field_type,
                                parent_id,
                                enclosing_type,
                                member_kind,
                                &mods,
                                start_line,
                                end_line,
                                start_col,
                                end_col,
                                enclosing_is_test,
                            );
                        }
                    }
                    if !cursor.goto_next_sibling() {
                        break;
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn emit_field_member(
        &mut self,
        name: &str,
        data_type: &str,
        parent_id: &str,
        enclosing_type: Option<&str>,
        member_kind: &'static str,
        mods: &CSharpModifiers,
        start_line: u32,
        end_line: u32,
        start_col: u32,
        end_col: u32,
        is_test: bool,
    ) {
        let qualified_name = match enclosing_type {
            Some(enc) => {
                let mut s = String::with_capacity(enc.len() + 1 + name.len());
                s.push_str(enc);
                s.push('.');
                s.push_str(name);
                s
            }
            None => name.to_owned(),
        };

        let field_id = ids::member_id(self.ctx.file_path, &qualified_name);
        let mut extracted = ExtractedNode::new(&field_id, NodeKind::Member, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("csharp")
            .with_symbol(&qualified_name)
            .with_visibility(mods.visibility)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", start_col)
            .with_prop("end_col", end_col)
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", end_line.saturating_sub(start_line).saturating_add(1))
            .with_prop("member_kind", member_kind)
            .with_prop("is_test", is_test)
            .with_prop("is_static", mods.is_static);

        if !data_type.is_empty() {
            extracted = extracted.with_prop("data_type", data_type);
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &field_id, RelationshipKind::Contains));
    }

    pub(super) fn ensure_table_node(&mut self, table_name: &str) -> String {
        let tbl_id = ids::table_id(table_name);
        if self.seen_table_ids.insert(tbl_id.clone()) {
            let tbl_node = ExtractedNode::new(&tbl_id, NodeKind::Table, table_name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path);
            self.pf.add_node(tbl_node);
        }
        tbl_id
    }

    pub(super) fn scan_body_semantics(
        &mut self,
        body: Node<'_>,
        scope_id: &str,
        enclosing_type: Option<&str>,
        is_test: bool,
        fn_params: &[ParamInfo<'a>],
        mut sink_arg_idents: Option<&mut FxHashSet<&'a str>>,
    ) {
        let src = self.ctx.source;
        let mut seen_calls: FxHashSet<&str> = FxHashSet::default();

        // Extract control-flow Scope nodes (catch, try, if/branch, loop, switch)
        // Collect semantic items in a single iterative walk.
        let mut invocations: Vec<(Node<'_>, u32, u32)> = Vec::new();
        let mut object_creations: Vec<(Node<'_>, u32, u32)> = Vec::new();
        let mut assignments: Vec<Node<'_>> = Vec::new();
        let mut sql_literals: Vec<(&str, u32)> = Vec::new();

        let k = kinds();
        let mut local_var_decls: Vec<Node<'_>> = Vec::new();
        walk_preorder_pruning(body, |n| {
            let nid = n.kind_id();
            if nid == k.invocation_expression {
                let (line, col) = start_position_1based(n);
                invocations.push((n, line, col));
                true
            } else if nid == k.assignment_expression {
                if !is_test {
                    assignments.push(n);
                }
                true
            } else if nid == k.variable_declaration {
                local_var_decls.push(n);
                true
            } else if nid == k.object_creation_expression {
                if !is_test {
                    let (line, col) = start_position_1based(n);
                    object_creations.push((n, line, col));
                }
                true
            } else if nid == k.string_literal
                || nid == k.verbatim_string_literal
                || nid == k.raw_string_literal
                || nid == k.interpolated_string_expression
            {
                if !is_test {
                    let text = node_text(n, src);
                    if ce_parsers_shared::looks_like_sql(strip_csharp_string_delimiters(text)) {
                        let (line, _) = start_position_1based(n);
                        sql_literals.push((text, line));
                    }
                }
                false
            } else {
                true
            }
        });

        // Seed Layer 5 SemanticArgumentPropagator from semantic property assignments
        // (e.g., `cmd.CommandText = sql;`, `conn.ConnectionString = cs;`).
        for assign in assignments {
            if let (Some(lhs), Some(rhs)) = (
                assign.child_by_field_name("left"),
                assign.child_by_field_name("right"),
            ) {
                let lhs_text = node_text_trimmed(lhs, src);
                let prop_name = lhs_text.rsplit('.').next().unwrap_or(lhs_text);
                if let Some(nature) = self
                    .pf
                    .semantic_profile
                    .resolve_object_property_nature("", prop_name)
                {
                    let rhs_text = node_text_trimmed(rhs, src);
                    let mut ref_param_idx: Option<usize> = None;
                    walk_preorder(rhs, |n| {
                        if n.kind_id() == k.identifier {
                            let id = node_text_trimmed(n, src);
                            if !id.is_empty() {
                                if let Some(idents) = sink_arg_idents.as_deref_mut() {
                                    idents.insert(id);
                                }
                                if ref_param_idx.is_none()
                                    && let Some(pos) = fn_params.iter().position(|p| p.name == id)
                                {
                                    ref_param_idx = Some(pos);
                                }
                            }
                        }
                    });
                    if !rhs_text.is_empty() && rhs_text.len() <= 120 {
                        let (aline, acol) = start_position_1based(rhs);
                        self.pf.call_slices.push(ce_parsers_shared::CallSliceSignal {
                            caller_id: scope_id.to_owned(),
                            file_path: self.ctx.file_path.to_owned(),
                            callee: lhs_text.to_owned(),
                            method_name: prop_name.to_owned(),
                            arg_index: 0,
                            raw_expr: rhs_text.to_owned(),
                            referenced_param_index: ref_param_idx,
                            line: aline,
                            col: acol,
                            is_test,
                            nature: Some(nature),
                        });
                    }
                }
            }
        }

        // Record local variable type bindings (`Foo x = ...`, `var x = new Foo(...)`)
        // for receiver-typed CALLS resolution in SymbolTable.
        for vdecl in local_var_decls {
            let raw_ty = child_by_field_text(vdecl, "type", src).unwrap_or("");
            let mut vc = vdecl.walk();
            if vc.goto_first_child() {
                loop {
                    let d = vc.node();
                    if d.kind_id() == k.variable_declarator {
                        let vname = child_by_field_text(d, "name", src).or_else(|| {
                            first_child_of_kind_id(d, k.identifier)
                                .map(|n| node_text_trimmed(n, src))
                        });
                        if let Some(vn) = vname
                            && !vn.is_empty()
                        {
                            if !raw_ty.is_empty() && raw_ty != "var" {
                                self.pf.add_var_binding(vn, raw_ty);
                            } else if let Some(oc) =
                                first_child_of_kind_id(d, k.object_creation_expression)
                                && let Some(ct) = child_by_field_text(oc, "type", src)
                                && !ct.is_empty()
                            {
                                self.pf.add_var_binding(vn, ct);
                            }
                        }
                    }
                    if !vc.goto_next_sibling() {
                        break;
                    }
                }
            }
        }

        for (inv, line, col) in invocations {
            let Some(fn_expr) = inv.child_by_field_name("function") else {
                continue;
            };

            let (receiver, callee) = extract_callee(fn_expr, src);
            if callee.is_empty() {
                continue;
            }

            // Record CallSite for declarative C# library/framework semantic extensions
            if !is_test {
                self.semantics.calls.push(CallSite {
                    receiver: receiver.unwrap_or(""),
                    method: callee,
                    full_callee: node_text_trimmed(fn_expr, src),
                    args: extract_call_args(inv, src),
                    line,
                    col,
                    enclosing_id: scope_id.to_owned(),
                });
            }

            // Extract CallLiteral & Layer 3 CallSliceSignals for Layer 5 SemanticArgumentPropagator
            self.extract_call_literals(
                inv,
                scope_id,
                receiver,
                callee,
                is_test,
                fn_params,
                sink_arg_idents.as_deref_mut(),
            );

            // Event / Message publishing heuristics
            if matches!(
                callee,
                "Publish" | "PublishAsync" | "Send" | "SendAsync" | "Enqueue"
            ) {
                let mut uref = UnresolvedRef::new(scope_id, callee, RelationshipKind::Publishes)
                    .with_line(line);
                if let Some(r) = receiver {
                    uref = uref.with_qualifier(r);
                }
                self.pf.add_unresolved(uref);
            }

            // Standard CALLS reference (deduplicated per scope)
            if seen_calls.insert(callee) {
                let mut uref =
                    UnresolvedRef::new(scope_id, callee, RelationshipKind::Calls).with_line(line);
                if let Some(r) = receiver {
                    uref = uref.with_qualifier(r);
                }
                self.pf.add_unresolved(uref);
            }
        }

        // Record object creations as CallSites for declarative library extensions
        // (e.g. ADO.NET SqlCommand/NpgsqlCommand, HttpClient, etc.) and extract CallLiterals.
        for (obj_node, line, col) in object_creations {
            if let Some(ty_raw) = child_by_field_text(obj_node, "type", src) {
                let simple = last_segment(strip_generic_args(ty_raw));
                self.extract_call_literals(obj_node, scope_id, None, simple, is_test, fn_params, None);
                if !simple.is_empty() {
                    self.semantics.calls.push(CallSite {
                        receiver: simple,
                        method: simple,
                        full_callee: simple,
                        args: extract_call_args(obj_node, src),
                        line,
                        col,
                        enclosing_id: scope_id.to_owned(),
                    });
                }
            }
        }

        // SQL queries & table reads/writes from validated SQL string literals
        for (raw_sql, line) in sql_literals {
            let cleaned = strip_csharp_string_delimiters(raw_sql);
            let sql_ops = ce_parsers_shared::extract_sql_table_ops(cleaned);
            if sql_ops.is_empty() {
                continue;
            }
            self.query_counter = self.query_counter.saturating_add(1);
            let mut q_key = String::with_capacity(24);
            if let Some(enc) = enclosing_type {
                q_key.push_str(enc);
                q_key.push(':');
            }
            q_key.push_str("sql_");
            push_u32(&mut q_key, self.query_counter);

            let q_id = ids::query_id(self.ctx.file_path, &q_key);
            let q_name = ce_parsers_shared::classify_sql_query_name(cleaned);
            let preview = if cleaned.len() > 200 {
                &cleaned[..cleaned.floor_char_boundary(200)]
            } else {
                cleaned
            };
            let q_node = ExtractedNode::new(&q_id, NodeKind::Query, q_name)
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_line_range(line, line)
                .with_prop("line", line)
                .with_prop("sql_preview", preview)
                .with_prop("raw_sql", preview);
            self.pf.add_node(q_node);
            self.pf
                .add_edge(ExtractedEdge::new(scope_id, &q_id, RelationshipKind::QueriesDb));

            for op in sql_ops {
                let tbl_id = self.ensure_table_node(&op.table_name);
                self.pf
                    .add_edge(ExtractedEdge::new(scope_id, &tbl_id, op.rel_kind));
                self.pf
                    .add_edge(ExtractedEdge::new(&q_id, &tbl_id, op.rel_kind));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn extract_call_literals(
        &mut self,
        inv: Node<'_>,
        caller_id: &str,
        receiver: Option<&str>,
        callee: &str,
        is_test: bool,
        fn_params: &[ParamInfo<'a>],
        mut sink_arg_idents: Option<&mut FxHashSet<&'a str>>,
    ) {
        let src = self.ctx.source;
        let k = kinds();
        let Some(args) = inv
            .child_by_field_name("arguments")
            .or_else(|| first_child_of_kind_id(inv, k.argument_list))
        else {
            return;
        };

        let is_sink = !is_test && is_csharp_semantic_sink(receiver, callee);
        let mut full_callee: Option<String> = None;
        let mut string_role: Option<&'static str> = None;

        let mut arg_index = 0u32;
        let mut cursor = args.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let arg = cursor.node();
            if arg.kind_id() == k.argument {
                let direct_nature = if !is_test {
                    let callee_s_ref =
                        full_callee.get_or_insert_with(|| format_csharp_callee(receiver, callee));
                    self.pf
                        .semantic_profile
                        .resolve_parameter_nature(callee_s_ref, arg_index)
                        .or_else(|| {
                            self.pf
                                .semantic_profile
                                .resolve_parameter_nature(callee, arg_index)
                        })
                } else {
                    None
                };
                let mut ref_param_idx: Option<usize> = None;
                if !is_test {
                    walk_preorder(arg, |n| {
                        if n.kind_id() == k.identifier {
                            let id = node_text_trimmed(n, src);
                            if !id.is_empty() {
                                if (is_sink || direct_nature.is_some())
                                    && let Some(idents) = sink_arg_idents.as_deref_mut()
                                {
                                    idents.insert(id);
                                }
                                if ref_param_idx.is_none()
                                    && let Some(pos) =
                                        fn_params.iter().position(|p| p.name == id)
                                {
                                    ref_param_idx = Some(pos);
                                }
                            }
                        }
                    });
                }

                if !is_test && arg_index < 6 {
                    let expr_text = node_text_trimmed(arg, src);
                    if !expr_text.is_empty()
                        && expr_text.len() <= 120
                        && !matches!(expr_text, "this" | "null" | "true" | "false" | "default")
                    {
                        let (aline, acol) = start_position_1based(arg);
                        let callee_s = full_callee
                            .get_or_insert_with(|| format_csharp_callee(receiver, callee))
                            .clone();
                        self.pf.call_slices.push(ce_parsers_shared::CallSliceSignal {
                            caller_id: caller_id.to_owned(),
                            file_path: self.ctx.file_path.to_owned(),
                            callee: callee_s,
                            method_name: callee.to_owned(),
                            arg_index: arg_index as usize,
                            raw_expr: expr_text.to_owned(),
                            referenced_param_index: ref_param_idx,
                            line: aline,
                            col: acol,
                            is_test,
                            nature: direct_nature,
                        });
                    }
                }
                if !is_test
                    && let Some((expr_node, LiteralKind::String)) = find_argument_literal(arg)
                {
                    let val = strip_csharp_string_delimiters(node_text(expr_node, src));
                    if !val.trim().is_empty() {
                        let (lit_line, lit_col) = start_position_1based(expr_node);
                        let lit_id = call_literal_id(self.ctx.file_path, lit_line, lit_col);
                        if self.seen_lit_ids.insert(lit_id.clone()) {
                            let callee_s = full_callee
                                .get_or_insert_with(|| format_csharp_callee(receiver, callee))
                                .clone();
                            let role = *string_role
                                .get_or_insert_with(|| classify_call_literal_role(receiver, callee));
                            let display_name: std::borrow::Cow<'_, str> =
                                if val.chars().count() > 80 {
                                    let prefix: String = val.chars().take(77).collect();
                                    std::borrow::Cow::Owned(format!("{prefix}..."))
                                } else {
                                    std::borrow::Cow::Borrowed(val)
                                };
                            let lit_node =
                                ExtractedNode::new(&lit_id, NodeKind::CallLiteral, display_name.as_ref())
                                    .with_path(self.ctx.file_path)
                                    .with_file_path(self.ctx.file_path)
                                    .with_prop("value", val)
                                    .with_prop("callee", callee_s.as_str())
                                    .with_prop("arg_index", arg_index)
                                    .with_prop("line", lit_line)
                                    .with_prop("column", lit_col)
                                    .with_prop("start_line", lit_line)
                                    .with_prop("role", role)
                                    .with_prop("literal_kind", "string")
                                    .with_prop("is_decorator", false)
                                    .with_prop("is_test", is_test);
                            self.pf.add_node(lit_node);
                            self.pf.add_edge(ExtractedEdge::new(
                                caller_id,
                                &lit_id,
                                RelationshipKind::PassesLiteral,
                            ));
                        }
                    }
                }
                arg_index = arg_index.saturating_add(1);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

fn format_csharp_callee(receiver: Option<&str>, callee: &str) -> String {
    match receiver {
        Some(r) => {
            let clean_r = r.strip_prefix("this.").unwrap_or(r);
            let mut s = String::with_capacity(clean_r.len() + 1 + callee.len());
            s.push_str(clean_r);
            s.push('.');
            s.push_str(callee);
            s
        }
        None => callee.to_owned(),
    }
}

fn is_csharp_semantic_sink(receiver: Option<&str>, callee: &str) -> bool {
    if matches!(
        callee,
        "ReadAllText"
            | "ReadAllTextAsync"
            | "ReadAllBytes"
            | "ReadAllBytesAsync"
            | "ReadAllLines"
            | "ReadAllLinesAsync"
            | "WriteAllText"
            | "WriteAllTextAsync"
            | "WriteAllBytes"
            | "WriteAllBytesAsync"
            | "OpenRead"
            | "OpenWrite"
            | "PostAsync"
            | "GetAsync"
            | "PutAsync"
            | "DeleteAsync"
            | "PatchAsync"
            | "GetStringAsync"
            | "GetByteArrayAsync"
            | "GetStreamAsync"
            | "GetFromJsonAsync"
            | "PostAsJsonAsync"
            | "PutAsJsonAsync"
            | "ExecuteRawAsync"
            | "ExecuteSqlRaw"
            | "ExecuteSqlRawAsync"
            | "FromSqlRaw"
            | "QueryAsync"
            | "QueryFirstOrDefaultAsync"
            | "ExecuteAsync"
            | "Publish"
            | "PublishAsync"
    ) {
        return true;
    }
    if let Some(r) = receiver {
        let low = r.to_ascii_lowercase();
        if (low.contains("http") || low.contains("client") || low.contains("bus") || low.contains("repo"))
            && matches!(callee, "SendAsync" | "Send" | "RequestAsync")
        {
            return true;
        }
    }
    false
}
