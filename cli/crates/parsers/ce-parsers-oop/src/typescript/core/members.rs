use super::*;

const TS_SCOPE_PROFILE: ce_uast::enricher::ScopeAnalysisProfile<'static> =
    ce_uast::enricher::ScopeAnalysisProfile {
        linear_scan_methods: &[
            "find",
            "findIndex",
            "some",
            "every",
            "filter",
            "includes",
            "indexOf",
            "lastIndexOf",
        ],
        functional_loop_methods: &[
            "forEach",
            "map",
            "flatMap",
            "filter",
            "reduce",
            "some",
            "every",
        ],
    };

impl<'a, 'b> TsWalker<'a, 'b> {
    pub(super) fn handle_method(
        &mut self,
        node: Node<'_>,
        class_id: &str,
        class_name: &str,
        controller_prefix: Option<&str>,
    ) {
        let src = self.ctx.source;
        let Some(raw_name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let name = strip_quotes(raw_name);
        if name.is_empty() {
            return;
        }

        let mut qualified = String::with_capacity(class_name.len() + 1 + name.len());
        qualified.push_str(class_name);
        qualified.push('.');
        qualified.push_str(name);

        let (start_line, end_line) = line_range(node);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);
        let node_name = if !class_name.is_empty() && !class_id.contains(":Type:") {
            qualified.as_str()
        } else {
            name
        };
        let fn_id = self.alloc_fn_id(node_name);

        let k = self.k;
        let is_async = has_child_keyword(node, "async", src);
        let is_static = has_child_keyword(node, "static", src);
        let visibility = extract_ts_visibility(node, src, k);
        let param_count = count_ts_parameters(node, k);
        let body_opt = node.child_by_field_name("body");
        let uast_scope_res = body_opt.map(|body| {
            self.uast_arena.clear();
            let uast_root =
                crate::typescript::uast::convert_ts_body_to_uast(&mut self.uast_arena, body, src, k);
            ce_uast::enricher::analyze_function_body_scopes_with_profile(
                &self.uast_arena,
                uast_root,
                src,
                TS_SCOPE_PROFILE,
            )
        });
        let complexity = uast_scope_res
            .as_ref()
            .map(|r| r.metrics.cyclomatic_complexity)
            .unwrap_or(1);

        let mut extracted = ExtractedNode::new(&fn_id, NodeKind::Function, node_name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language(self.lang_label)
            .with_symbol(&qualified)
            .with_visibility(visibility)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_complexity(complexity)
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", loc)
            .with_prop("member_kind", "method")
            .with_prop("is_async", is_async)
            .with_prop("is_static", is_static)
            .with_prop("is_exported", false)
            .with_prop("is_test", self.is_test)
            .with_prop("parameter_count", param_count);
        if let Some(ref scope_res) = uast_scope_res {
            ce_parsers_shared::apply_uast_scope_metrics(&mut extracted, &scope_res.metrics);
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(class_id, &fn_id, RelationshipKind::Contains));

        // Collect decorators (direct children or preceding siblings in class_body)
        let prefix = controller_prefix.unwrap_or("");
        for dec in collect_direct_decorators(node, k) {
            self.record_decorator(dec, class_id, &fn_id, name, prefix, false, false);
        }
        for dec in collect_preceding_sibling_decorators(node, k) {
            self.record_decorator(dec, class_id, &fn_id, name, prefix, false, false);
        }

        if !self.is_test
            && let Some(ref scope_res) = uast_scope_res
        {
            emit_uast_scopes(
                self.pf,
                self.ctx.file_path,
                &fn_id,
                &scope_res.scopes,
                self.is_test,
                &mut self.seen_scope_ids,
            );
        }

        let mut sink_arg_idents: FxHashSet<&'a str> = FxHashSet::default();
        self.emit_parameters_for_fn(node, &fn_id, &qualified, &sink_arg_idents);
        if let Some(body) = body_opt {
            let mut local_calls = FxHashSet::default();
            self.walk_body(
                body,
                &fn_id,
                0,
                0,
                &mut local_calls,
                false,
                Some(&mut sink_arg_idents),
            );
        }
    }

    pub(super) fn handle_class_field(
        &mut self,
        node: Node<'_>,
        class_id: &str,
        class_name: &str,
        controller_prefix: Option<&str>,
    ) {
        let src = self.ctx.source;
        let Some(raw_name) = child_by_field_text(node, "name", src) else {
            return;
        };
        let name = strip_quotes(raw_name);
        if name.is_empty() {
            return;
        }

        let k = self.k;
        let fn_init_opt = node.child_by_field_name("value").and_then(|val| {
            let unwrapped = unwrap_ts_expr(val, k);
            k.is_function_expr(unwrapped.kind_id()).then_some(unwrapped)
        });

        let mut qualified = String::with_capacity(class_name.len() + 1 + name.len());
        qualified.push_str(class_name);
        qualified.push('.');
        qualified.push_str(name);
        let (start_line, end_line) = line_range(node);
        let mem_id = self.alloc_member_id(name, start_line);

        let visibility = extract_ts_visibility(node, src, k);
        let init_text = node
            .child_by_field_name("value")
            .map(|v| ce_parsers_shared::bounded_initializer_text(node_text_trimmed(v, src), 512))
            .unwrap_or_default();
        let var_type = ce_parsers_shared::classify_raw_variable(name, &init_text, "class", false)
            .unwrap_or_else(|| "field".to_owned());
        let mut extracted = ExtractedNode::new(&mem_id, NodeKind::Member, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language(self.lang_label)
            .with_symbol(&qualified)
            .with_visibility(visibility)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", end_line.saturating_sub(start_line).saturating_add(1))
            .with_prop("member_kind", "field")
            .with_prop("variable_type", var_type)
            .with_prop("initializer_expression", init_text)
            .with_prop("is_constant", false);
        if let Some(ty) = extract_type_annotation_text(node, src, k).or_else(|| {
            node.child_by_field_name("value")
                .and_then(|v| infer_ts_initializer_type(v, src, k))
        }) {
            extracted = extracted.with_prop("data_type", ty);
        }
        if let Some(sval) = extract_ts_const_string(node.child_by_field_name("value"), src, k) {
            extracted = extracted.with_prop("value", sval);
        } else if let Some(expr) =
            extract_ts_foldable_expr(node.child_by_field_name("value"), src, k)
        {
            self.const_list
                .push(serde_json::json!([name, start_line, expr]));
        }
        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(class_id, &mem_id, RelationshipKind::Contains));

        // Record decorators on class fields (e.g. TypeORM `@Column({ default: () => ... })`, `@ManyToOne(() => ...)`)
        let prefix = controller_prefix.unwrap_or("");
        for dec in collect_direct_decorators(node, k) {
            self.record_decorator(dec, class_id, &mem_id, name, prefix, false, false);
            self.extract_decorator_object_functions(dec, class_id, name);
        }
        for dec in collect_preceding_sibling_decorators(node, k) {
            self.record_decorator(dec, class_id, &mem_id, name, prefix, false, false);
            self.extract_decorator_object_functions(dec, class_id, name);
        }

        // Scan initializer for arrow/function method, object literal properties, or calls/expressions
        if let Some(fn_unwrapped) = fn_init_opt {
            self.handle_function(fn_unwrapped, class_id, Some((class_name, name)), false, "method");
            return;
        }
        if let Some(val) = node.child_by_field_name("value") {
            let unwrapped = unwrap_ts_expr(val, k);
            if unwrapped.kind_id() == k.object {
                self.extract_object_literal_members(unwrapped, class_id, &qualified, false, 0);
            } else {
                let mut local_calls = FxHashSet::default();
                self.walk_body(val, class_id, 0, 0, &mut local_calls, false, None);
            }
        }
    }

    /// Extracts arrow/function values nested inside decorator argument object literals
    /// (e.g. `@Column({ default: () => 'CURRENT_TIMESTAMP' }) create_date: Date` -> `create_date.default`).
    pub(super) fn extract_decorator_object_functions(&mut self, dec: Node<'_>, owner_id: &str, field_name: &str) {
        let k = self.k;
        let Some(call) = first_child_of_kind_id(dec, k.call_expression) else {
            return;
        };
        let Some(args) = call.child_by_field_name("arguments") else {
            return;
        };
        let mut cursor = args.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let arg = unwrap_ts_expr(cursor.node(), k);
            if arg.kind_id() == k.object {
                self.extract_object_literal_members(arg, owner_id, field_name, false, 0);
            } else if arg.is_named() {
                let mut local_calls = FxHashSet::default();
                self.walk_body(arg, owner_id, 0, 0, &mut local_calls, false, None);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn handle_function(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        override_name: Option<(&str, &str)>,
        is_exported: bool,
        member_kind: &'static str,
    ) {
        let src = self.ctx.source;
        let (short_name, qualified_name) = match override_name {
            Some((owner, name)) if !owner.is_empty() => {
                let mut q = String::with_capacity(owner.len() + 1 + name.len());
                q.push_str(owner);
                q.push('.');
                q.push_str(name);
                (name, q)
            }
            Some((_, name)) => (name, name.to_owned()),
            None => {
                let Some(n) = child_by_field_text(node, "name", src) else {
                    return;
                };
                (n, n.to_owned())
            }
        };

        let (start_line, end_line) = line_range(node);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);
        let node_name = if member_kind != "method" || !parent_id.contains(":Type:") {
            qualified_name.as_str()
        } else {
            short_name
        };
        let fn_id = self.alloc_fn_id(node_name);

        let k = self.k;
        let is_async = has_child_keyword(node, "async", src);
        let param_count = count_ts_parameters(node, k);
        let body_opt = node.child_by_field_name("body");
        let uast_scope_res = body_opt.map(|body| {
            self.uast_arena.clear();
            let uast_root =
                crate::typescript::uast::convert_ts_body_to_uast(&mut self.uast_arena, body, src, k);
            ce_uast::enricher::analyze_function_body_scopes_with_profile(
                &self.uast_arena,
                uast_root,
                src,
                TS_SCOPE_PROFILE,
            )
        });
        let complexity = uast_scope_res
            .as_ref()
            .map(|r| r.metrics.cyclomatic_complexity)
            .unwrap_or(1);
        let is_component = is_pascal_case(short_name) && contains_jsx(node, k);

        let mut extracted = ExtractedNode::new(&fn_id, NodeKind::Function, node_name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language(self.lang_label)
            .with_symbol(&qualified_name)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", (node.start_position().column as u32).saturating_add(1))
            .with_prop("end_col", (node.end_position().column as u32).saturating_add(1))
            .with_complexity(complexity)
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", loc)
            .with_prop("member_kind", member_kind)
            .with_prop("is_async", is_async)
            .with_prop("is_exported", is_exported)
            .with_prop("is_test", self.is_test)
            .with_prop("parameter_count", param_count);
        if let Some(ref scope_res) = uast_scope_res {
            ce_parsers_shared::apply_uast_scope_metrics(&mut extracted, &scope_res.metrics);
        }

        if is_component {
            extracted = extracted
                .with_prop("is_component", true)
                .with_prop("entity_kind", "component");
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &fn_id, RelationshipKind::Contains));
        if parent_id != self.file_id
            && !parent_id.contains(":type:")
            && !parent_id.contains(":Type:")
        {
            self.pf
                .add_edge(ExtractedEdge::new(parent_id, &fn_id, RelationshipKind::Calls));
        }

        if !self.is_test
            && let Some(ref scope_res) = uast_scope_res
        {
            emit_uast_scopes(
                self.pf,
                self.ctx.file_path,
                &fn_id,
                &scope_res.scopes,
                self.is_test,
                &mut self.seen_scope_ids,
            );
        }

        let is_arrow = node.kind_id() == k.arrow_function;
        let prev_in_arrow = self.in_arrow_fn;
        self.in_arrow_fn = is_arrow;
        let mut sink_arg_idents: FxHashSet<&'a str> = FxHashSet::default();
        if !self.is_test {
            if !is_arrow {
                self.emit_parameters_for_fn(node, &fn_id, &qualified_name, &sink_arg_idents);
            }
            if let Some(params) = node
                .child_by_field_name("parameters")
                .or_else(|| first_child_of_kind_id(node, k.formal_parameters))
            {
                let mut pc = params.walk();
                if pc.goto_first_child() {
                    loop {
                        let c = pc.node();
                        if let Some((pname, _)) = extract_ts_param_info(c, src, k)
                            && let Some(def_val) = c.child_by_field_name("value").or_else(|| {
                                (c.kind_id() == k.assignment_pattern)
                                    .then(|| c.child_by_field_name("right"))
                                    .flatten()
                            })
                            && let Some(expr) = extract_ts_foldable_expr(Some(def_val), src, k)
                        {
                            let (pline, _) = line_range(c);
                            self.const_list
                                .push(serde_json::json!([pname, pline, expr]));
                        }
                        if !pc.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
        }
        if let Some(body) = body_opt {
            let mut local_calls = FxHashSet::default();
            self.walk_body(
                body,
                &fn_id,
                0,
                0,
                &mut local_calls,
                false,
                Some(&mut sink_arg_idents),
            );
        }
        self.in_arrow_fn = prev_in_arrow;
    }

    pub(super) fn handle_var_decl(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        is_exported: bool,
        is_top_level: bool,
    ) {
        let src = self.ctx.source;
        let k = self.k;
        let is_const = node_text_trimmed(node, src).starts_with("const ");
        let (start_line, end_line) = line_range(node);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);

        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let child = cursor.node();
            if child.kind_id() == k.variable_declarator {
                let name = child_by_field_text(child, "name", src);
                let value = child.child_by_field_name("value");

                // CommonJS `const x = require("mod")`
                if let Some(val) = value {
                    self.extract_require_calls(val);
                }

                if let Some(name) = name
                    && !name.is_empty()
                {
                    let unwrapped = value.map(|v| unwrap_ts_expr(v, k));
                    if is_simple_identifier(name)
                        && let Some(ty) = extract_type_annotation_text(child, src, k)
                            .or_else(|| value.and_then(|v| infer_ts_initializer_type(v, src, k)))
                    {
                        self.pf.add_var_binding(name, ty);
                    }
                    if is_simple_identifier(name)
                        && let Some(expr) = extract_ts_foldable_expr(value, src, k)
                    {
                        self.const_list
                            .push(serde_json::json!([name, start_line, expr]));
                    }
                    // Top-level variables are always global Members in C# (`isGlobal = true`),
                    // including `const fn = () => {}`, `var`/`let`, and destructured bindings,
                    // deduplicated per parent container by name (`TryInsertVariable`).
                    if is_top_level
                        && self
                            .seen_member_names_by_parent
                            .insert((parent_id.to_owned(), name.to_owned()))
                    {
                        let mem_id = self.alloc_member_id(name, start_line);
                        let init_text = value
                            .map(|v| {
                                ce_parsers_shared::bounded_initializer_text(
                                    node_text_trimmed(v, src),
                                    512,
                                )
                            })
                            .unwrap_or_default();
                        let var_type = ce_parsers_shared::classify_raw_variable(
                            name, &init_text, "global", is_const,
                        )
                        .unwrap_or_else(|| "variable".to_owned());
                        let mut extracted = ExtractedNode::new(&mem_id, NodeKind::Member, name)
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path)
                            .with_language(self.lang_label)
                            .with_symbol(name)
                            .with_line_range(start_line, end_line)
                            .with_prop("start_col", (child.start_position().column as u32).saturating_add(1))
                            .with_prop("end_col", (child.end_position().column as u32).saturating_add(1))
                            .with_prop("line_start", start_line)
                            .with_prop("line_end", end_line)
                            .with_prop("loc", loc)
                            .with_prop("member_kind", "variable")
                            .with_prop("variable_type", var_type)
                            .with_prop("initializer_expression", init_text)
                            .with_prop("is_exported", is_exported)
                            .with_prop("is_constant", is_const)
                            .with_prop("is_static", true);
                        if let Some(sval) = extract_ts_const_string(value, src, k) {
                            extracted = extracted.with_prop("value", sval);
                        } else if let Some(expr) = extract_ts_foldable_expr(value, src, k) {
                            extracted = extracted.with_prop("value", expr);
                        }
                        self.pf.add_node(extracted);
                        self.pf.add_edge(ExtractedEdge::new(
                            parent_id,
                            &mem_id,
                            RelationshipKind::Contains,
                        ));
                    }

                    if is_simple_identifier(name)
                        && let Some(val) = unwrapped
                        && let Some(fn_node) = unwrap_function_value(val, src, k)
                    {
                        self.handle_function(
                            fn_node,
                            parent_id,
                            Some(("", name)),
                            is_exported,
                            "function",
                        );
                        // Also capture outer HOC/wrapper call (e.g. `React.memo(...)`) or IIFE call arguments
                        if val.kind_id() == k.call_expression {
                            let is_iife = val
                                .child_by_field_name("function")
                                .map(|f| unwrap_ts_expr(f, k))
                                .is_some_and(|f| f.id() == fn_node.id());
                            if is_iife {
                                self.emit_call_arguments_and_literals(
                                    val,
                                    parent_id,
                                    name,
                                    false,
                                    None,
                                );
                                if let Some(args) = val.child_by_field_name("arguments") {
                                    let mut local_calls = FxHashSet::default();
                                    self.walk_body(
                                        args,
                                        parent_id,
                                        0,
                                        0,
                                        &mut local_calls,
                                        is_top_level,
                                        None,
                                    );
                                }
                            } else {
                                self.record_call_expression(
                                    val,
                                    parent_id,
                                    is_top_level,
                                    None,
                                    None,
                                );
                            }
                        }
                    } else if let Some(val) = unwrapped {
                        if val.kind_id() == k.class_expr {
                            self.handle_class_named(val, parent_id, is_exported, &[], Some(name));
                        } else if is_top_level && val.kind_id() == k.object {
                            self.extract_object_literal_members(
                                val,
                                parent_id,
                                name,
                                is_exported,
                                0,
                            );
                        } else if is_top_level && val.kind_id() == k.array {
                            self.extract_array_object_functions(
                                val,
                                parent_id,
                                name,
                                is_exported,
                                0,
                            );
                        } else {
                            let mut local_calls = FxHashSet::default();
                            self.walk_body(
                                val,
                                parent_id,
                                0,
                                0,
                                &mut local_calls,
                                is_top_level,
                                None,
                            );
                        }
                    }
                } else if let Some(val) = value {
                    let mut local_calls = FxHashSet::default();
                    self.walk_body(val, parent_id, 0, 0, &mut local_calls, is_top_level, None);
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    /// Extracts properties (`pair`) and methods (`method_definition`, arrow/function values)
    /// from an object literal (`const config = { ... }`, `export default { async fetch() {} }`).
    pub(super) fn extract_object_literal_members(
        &mut self,
        obj_node: Node<'_>,
        owner_id: &str,
        owner_name: &str,
        is_exported: bool,
        depth: u8,
    ) {
        let src = self.ctx.source;
        let k = self.k;
        let mut route_key_entry: Option<(&str, u32, u32)> = None;
        let mut route_path_entry: Option<&str> = None;
        let mut cursor = obj_node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let child = cursor.node();
            let cid = child.kind_id();
            if cid == k.method_definition {
                self.handle_method(child, owner_id, owner_name, None);
            } else if cid == k.pair {
                if let Some(raw_key) = child_by_field_text(child, "key", src) {
                    let key = strip_quotes(raw_key);
                    if !key.is_empty() && key.len() <= 100 {
                        let raw_val_node = child.child_by_field_name("value");
                        if key == "route"
                            && let Some(sval) = extract_ts_const_string(raw_val_node, src, k)
                            && sval.len() >= 4
                            && sval
                                .bytes()
                                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                        {
                            let (sl, el) = line_range(child);
                            route_key_entry = Some((sval, sl, el));
                        } else if key == "path"
                            && let Some(sval) = extract_ts_const_string(raw_val_node, src, k)
                            && sval.starts_with('/')
                        {
                            route_path_entry = Some(sval);
                        }
                        let val_opt = raw_val_node.map(|v| unwrap_ts_expr(v, k));
                        if let Some(val) = val_opt
                            && k.is_function_expr(val.kind_id())
                        {
                            self.handle_function(
                                val,
                                owner_id,
                                Some((owner_name, key)),
                                is_exported,
                                "function",
                            );
                        } else if let Some(val) = val_opt {
                            let qualified = format!("{owner_name}.{key}");
                            if val.kind_id() == k.object && depth < MAX_OBJECT_LITERAL_DEPTH {
                                self.extract_object_literal_members(
                                    val,
                                    owner_id,
                                    &qualified,
                                    is_exported,
                                    depth + 1,
                                );
                            } else if val.kind_id() == k.array && depth < MAX_OBJECT_LITERAL_DEPTH {
                                self.extract_array_object_functions(
                                    val,
                                    owner_id,
                                    key,
                                    is_exported,
                                    depth + 1,
                                );
                            } else {
                                if !owner_name.is_empty() && is_simple_identifier(key) {
                                    if let Some(sval) = extract_ts_const_string(Some(val), src, k) {
                                        self.const_kv
                                            .entry(qualified)
                                            .or_insert_with(|| serde_json::Value::String(sval.to_owned()));
                                    } else if val.kind_id() == k.number {
                                        let ntxt = node_text_trimmed(val, src);
                                        if !ntxt.is_empty() {
                                            self.const_kv
                                                .entry(qualified)
                                                .or_insert_with(|| serde_json::Value::String(ntxt.to_owned()));
                                        }
                                    }
                                }
                                let mut local_calls = FxHashSet::default();
                                self.walk_body(val, owner_id, 0, 0, &mut local_calls, true, None);
                            }
                        }
                    }
                }
            } else if cid == k.spread_element {
                let mut local_calls = FxHashSet::default();
                self.walk_body(child, owner_id, 0, 0, &mut local_calls, false, None);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
        if let (Some((rkey, _sl, _el)), Some(rpath)) = (route_key_entry, route_path_entry) {
            let val = if !owner_name.is_empty()
                && rpath.starts_with('/')
                && owner_name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            {
                format!("${{SERVICE_DOMAINS.{owner_name}}}{rpath}")
            } else {
                rpath.to_owned()
            };
            self.const_kv
                .entry(rkey.to_owned())
                .or_insert_with(|| serde_json::Value::String(val));
        }
    }

    /// Walks an array literal (e.g. Angular `Routes` `children: [{ loadComponent: () => ... }]`)
    /// to extract arrow/function methods nested inside object elements while walking non-object items.
    pub(super) fn extract_array_object_functions(
        &mut self,
        arr_node: Node<'_>,
        owner_id: &str,
        owner_name: &str,
        is_exported: bool,
        depth: u8,
    ) {
        let k = self.k;
        let mut cursor = arr_node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            let elem = unwrap_ts_expr(cursor.node(), k);
            if elem.kind_id() == k.object && depth <= MAX_OBJECT_LITERAL_DEPTH {
                self.extract_object_literal_members(elem, owner_id, owner_name, is_exported, depth);
            } else if elem.kind_id() == k.call_expression && depth <= MAX_OBJECT_LITERAL_DEPTH {
                // Handle e.g. NestJS `@Module({ imports: [ FooModule.forRootAsync({ useFactory: (...) => ... }) ] })`
                let mut local_calls = FxHashSet::default();
                self.record_call_expression(elem, owner_id, true, Some(&mut local_calls), None);
                if let Some(args) = elem.child_by_field_name("arguments") {
                    let mut ac = args.walk();
                    if ac.goto_first_child() {
                        loop {
                            let arg = unwrap_ts_expr(ac.node(), k);
                            if arg.kind_id() == k.object {
                                self.extract_object_literal_members(
                                    arg,
                                    owner_id,
                                    owner_name,
                                    is_exported,
                                    depth + 1,
                                );
                            } else if arg.is_named() {
                                self.walk_body(
                                    arg,
                                    owner_id,
                                    0,
                                    0,
                                    &mut local_calls,
                                    true,
                                    None,
                                );
                            }
                            if !ac.goto_next_sibling() {
                                break;
                            }
                        }
                    }
                }
            } else if elem.is_named() {
                let mut local_calls = FxHashSet::default();
                self.walk_body(elem, owner_id, 0, 0, &mut local_calls, true, None);
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    pub(super) fn extract_require_calls(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let k = self.k;
        walk_preorder(node, |n| {
            if n.kind_id() == k.call_expression
                && let Some(func) = n.child_by_field_name("function")
                && node_text_trimmed(func, src) == "require"
                && let Some(spec) = first_ts_string_arg(n, src, k)
                && !spec.is_empty()
            {
                let (line, _) = start_position_1based(n);
                self.record_import(spec);
                self.pf.add_unresolved(
                    UnresolvedRef::new(&self.file_id, spec, RelationshipKind::DependsOn)
                        .with_line(line)
                        .with_prop("import_kind", "require"),
                );
            }
        });
    }

}
