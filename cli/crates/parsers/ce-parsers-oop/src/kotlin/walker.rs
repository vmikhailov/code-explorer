use super::*;

impl<'a, 'pf> KotlinWalkState<'a, 'pf> {
    pub(super) fn visit_function_decl(&mut self, node: Node<'_>, wctx: &WalkCtx<'_>) {
        let src = self.ctx.source;
        let name = extract_kotlin_ident(node, src);
        if name.is_empty() {
            self.visit_children(node, wctx);
            return;
        }

        let (start_line, end_line) = line_range(node);
        let fn_id = ids::function_id_with_line(self.ctx.file_path, name, start_line);
        let k = kinds();
        let body_opt = first_child_of_kind_id(node, k.function_body)
            .or_else(|| first_child_of_kind_id(node, k.block));
        let uast_scope_res = body_opt.map(|body| {
            self.uast_arena.clear();
            let uast_root = uast::convert_kotlin_body_to_uast(&mut self.uast_arena, body, src);
            ce_uast::enricher::analyze_function_body_scopes(&self.uast_arena, uast_root, src)
        });
        let cc = uast_scope_res
            .as_ref()
            .map(|r| r.metrics.cyclomatic_complexity)
            .unwrap_or(1);
        let annotations = extract_annotations(node, src);

        let fn_is_test = wctx.in_test
            || annotations.iter().any(|a| {
                matches!(
                    a.name.as_str(),
                    "Test" | "ParameterizedTest" | "RepeatedTest" | "TestFactory"
                )
            });

        let mut fn_node = ExtractedNode::new(&fn_id, NodeKind::Function, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("kotlin")
            .with_line_range(start_line, end_line)
            .with_complexity(cc)
            .with_prop("is_test", json!(fn_is_test));

        if annotations
            .iter()
            .any(|a| a.name.eq_ignore_ascii_case("Composable"))
        {
            fn_node.set_prop("composable", true);
        }

        self.pf.add_node(fn_node);
        if let Some(tctx) = wctx.type_ctx {
            self.pf
                .add_edge(ExtractedEdge::new(tctx.id, &fn_id, RelationshipKind::HasMethod));
        } else {
            self.pf.add_edge(ExtractedEdge::new(
                self.file_id,
                &fn_id,
                RelationshipKind::Contains,
            ));
        }

        // Parameters (`function_value_parameters` -> `parameter`)
        let mut first_param_type: Option<String> = None;
        if let Some(params_node) = first_child_of_kind_id(node, k.function_value_parameters) {
            let mut idx = 0usize;
            let mut cursor = params_node.walk();
            for child in params_node.children(&mut cursor) {
                if child.kind_id() == k.parameter {
                    let pname = extract_kotlin_ident(child, src);
                    if !pname.is_empty() {
                        let ptype = extract_param_type(child, src);
                        if idx == 0 {
                            first_param_type = ptype.clone();
                        }
                        let (pline, _) = line_range(child);
                        emit_parameter_node(
                            self.pf,
                            self.ctx.file_path,
                            &fn_id,
                            name,
                            idx,
                            pname,
                            ptype.as_deref(),
                            pline,
                            fn_is_test,
                        );
                        idx += 1;
                    }
                }
            }
        }

        // EntryPoint: `fun main(...)` or `@Scheduled`
        if name == "main" && wctx.type_ctx.is_none() {
            let ep_id = ids::entrypoint_id(self.project_key, "main", "main");
            self.pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_prop("kind", json!("main"))
                    .with_prop("line", json!(start_line)),
            );
            self.pf
                .add_edge(ExtractedEdge::new(&fn_id, &ep_id, RelationshipKind::Exposes));
        }
        if annotations
            .iter()
            .any(|a| a.name.eq_ignore_ascii_case("Scheduled") || a.name.eq_ignore_ascii_case("Cron"))
        {
            let ep_id = ids::entrypoint_id(self.project_key, "scheduled", name);
            self.pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_prop("kind", json!("scheduled"))
                    .with_prop("line", json!(start_line)),
            );
            self.pf
                .add_edge(ExtractedEdge::new(&fn_id, &ep_id, RelationshipKind::Exposes));
        }

        // Repository CRUD method inference
        if let Some(tctx) = wctx.type_ctx {
            if let Some(entity) = tctx.repository_entity {
                let lower = name.to_ascii_lowercase();
                let rel = if lower.starts_with("find")
                    || lower.starts_with("get")
                    || lower.starts_with("exists")
                    || lower.starts_with("count")
                    || lower.starts_with("read")
                    || lower.starts_with("query")
                {
                    Some(RelationshipKind::ReadsFrom)
                } else if lower.starts_with("delete")
                    || lower.starts_with("remove")
                    || lower.starts_with("save")
                    || lower.starts_with("insert")
                    || lower.starts_with("update")
                {
                    Some(RelationshipKind::WritesTo)
                } else {
                    None
                };
                if let Some(rel) = rel {
                    let tid = ids::table_id(entity);
                    self.pf.add_edge(ExtractedEdge::new(&fn_id, &tid, rel));
                }
            }

            if !matches!(name, "equals" | "hashCode" | "toString") {
                self.semantics.methods.push(MethodSite {
                    owner_id: tctx.id.to_owned(),
                    owner_type_name: tctx.name.to_owned(),
                    method_id: fn_id.clone(),
                    method_name: name,
                    visibility: "public",
                    line: start_line,
                    is_test: fn_is_test,
                });
            }
        }

        // Collect method-level annotations as DecoratorSites for declarative framework extensions
        let owner_for_dec = wctx.type_ctx.map(|t| t.id).unwrap_or(self.file_id);
        collect_kotlin_decorator_sites(
            node,
            src,
            owner_for_dec,
            &fn_id,
            name,
            false,
            &mut self.semantics.decorators,
        );

        // Room / JPA / MyBatis SQL annotations (@Query, @Select, @Insert, @Update, @Delete, @Upsert, *Provider)
        self.process_sql_annotations(
            &annotations,
            &fn_id,
            wctx.type_ctx,
            first_param_type.as_deref(),
            start_line,
        );

        // Dagger / Hilt @Binds / @Provides
        if annotations
            .iter()
            .any(|a| a.name == "Binds" || a.name == "Provides")
            && let Some(ref ptype) = first_param_type {
                let clean = clean_type_name(ptype);
                if !clean.is_empty() {
                    self.pf.add_unresolved(
                        UnresolvedRef::new(&fn_id, clean, RelationshipKind::DependsOn)
                            .with_line(start_line),
                    );
                }
            }

        if let Some(ref scope_res) = uast_scope_res {
            emit_uast_scopes(
                self.pf,
                self.ctx.file_path,
                &fn_id,
                &scope_res.scopes,
                fn_is_test,
                &mut self.seen_scope_ids,
            );
        }

        let next_ctx = WalkCtx {
            parent_id: &fn_id,
            enclosing_fn: Some(&fn_id),
            in_test: fn_is_test,
            ..*wctx
        };
        self.visit_children(node, &next_ctx);
    }

    pub(super) fn visit_property_decl(&mut self, node: Node<'_>, wctx: &WalkCtx<'_>) {
        let src = self.ctx.source;
        let k = kinds();
        if let Some(var_decl) = first_child_of_kind_id(node, k.variable_declaration) {
            let name = extract_kotlin_ident(var_decl, src);
            if !name.is_empty() {
                // Record string literal constants for channel / topic resolution
                if let Some(lit) = find_direct_string_initializer(node, src) {
                    self.string_vars.insert(name.to_owned(), lit);
                }
                if let Some(tctx) = wctx.type_ctx
                    && wctx.enclosing_fn.is_none() {
                        let mem_id = ids::member_id(self.ctx.file_path, name);
                        let (start_line, end_line) = line_range(node);
                        self.pf.add_node(
                            ExtractedNode::new(&mem_id, NodeKind::Member, name)
                                .with_path(self.ctx.file_path)
                                .with_file_path(self.ctx.file_path)
                                .with_language("kotlin")
                                .with_line_range(start_line, end_line),
                        );
                        self.pf.add_edge(ExtractedEdge::new(
                            tctx.id,
                            &mem_id,
                            RelationshipKind::HasMember,
                        ));
                    }
            }
        }
    }

    /// Returns `true` if children were already visited (e.g. Ktor route block with updated prefix).
    pub(super) fn visit_call_expression(&mut self, node: Node<'_>, wctx: &WalkCtx<'_>) -> bool {
        let src = self.ctx.source;
        let Some((receiver, method, full_callee)) = extract_call_parts(node, src) else {
            return false;
        };

        let (line, _) = line_range(node);
        let (_, col) = start_position_1based(node);
        let caller_id = wctx.enclosing_fn.unwrap_or(wctx.parent_id);

        if let Some(fn_id) = wctx.enclosing_fn {
            self.pf.add_unresolved(
                UnresolvedRef::new(fn_id, method, RelationshipKind::Calls).with_line(line),
            );
        }

        let args = extract_call_args(node, src);

        // Emit CallLiteral nodes for string & numeric arguments
        if let Some(fn_id) = wctx.enclosing_fn {
            for (idx, arg) in args.iter().enumerate() {
                if let Some(ref s) = arg.string_value {
                    let lid = format!(
                        "ws:lit:{}:{}:{}:{}",
                        ids::normalize_path(self.ctx.file_path),
                        line,
                        col,
                        idx
                    );
                    if self.seen_lit_ids.insert(lid) {
                        emit_call_literal_node(
                            self.pf,
                            self.ctx.file_path,
                            fn_id,
                            full_callee,
                            s,
                            false,
                            idx,
                            line,
                            col + idx as u32,
                            false,
                            wctx.in_test,
                        );
                    }
                } else if arg.is_numeric {
                    let lid = format!(
                        "ws:lit:{}:{}:{}:{}",
                        ids::normalize_path(self.ctx.file_path),
                        line,
                        col,
                        idx
                    );
                    if self.seen_lit_ids.insert(lid) {
                        emit_call_literal_node(
                            self.pf,
                            self.ctx.file_path,
                            fn_id,
                            full_callee,
                            arg.raw,
                            true,
                            idx,
                            line,
                            col + idx as u32,
                            false,
                            wctx.in_test,
                        );
                    }
                }
            }
        }

        // Ktor routing DSL: `routing { ... }`, `route("/prefix") { ... }`, `get("/path") { ... }`, `webSocket(...)`, `staticResources(...)`
        let k = kinds();
        let has_lambda = first_child_of_kind_id(node, k.annotated_lambda).is_some()
            || first_child_of_kind_id(node, k.lambda_literal).is_some();

        if method == "routing" && has_lambda {
            let next = WalkCtx {
                in_ktor_routing: true,
                ..*wctx
            };
            self.visit_lambda_children(node, &next);
            return true;
        }

        if method == "route" && has_lambda
            && let Some(seg) = args.first().and_then(|a| a.string_value.as_deref()) {
                let combined = normalize_http_route(wctx.ktor_prefix.unwrap_or(""), seg);
                let next = WalkCtx {
                    ktor_prefix: Some(&combined),
                    in_ktor_routing: true,
                    ..*wctx
                };
                self.visit_lambda_children(node, &next);
                return true;
            }

        if has_lambda && (wctx.in_ktor_routing || wctx.ktor_prefix.is_some()) {
            let lower_m = method.to_ascii_lowercase();
            let ktor_verb = match lower_m.as_str() {
                "get" => Some("GET"),
                "post" => Some("POST"),
                "put" => Some("PUT"),
                "delete" => Some("DELETE"),
                "patch" => Some("PATCH"),
                "head" => Some("HEAD"),
                "options" => Some("OPTIONS"),
                "websocket" => Some("WS"),
                _ => None,
            };
            if let Some(verb) = ktor_verb
                && (receiver.is_empty()
                    || receiver.eq_ignore_ascii_case("routing")
                    || receiver.eq_ignore_ascii_case("route"))
                {
                    let seg = args
                        .first()
                        .and_then(|a| a.string_value.as_deref())
                        .unwrap_or("");
                    let full_route = normalize_http_route(wctx.ktor_prefix.unwrap_or(""), seg);
                    self.emit_endpoint(caller_id, verb, &full_route, "ktor", line);
                    self.visit_lambda_children(node, wctx);
                    return true;
                }
        }

        if matches!(method, "staticResources" | "static")
            && (wctx.in_ktor_routing || wctx.ktor_prefix.is_some())
            && let Some(seg) = args.first().and_then(|a| a.string_value.as_deref()) {
                let full_route = normalize_http_route(wctx.ktor_prefix.unwrap_or(""), seg);
                self.emit_endpoint(caller_id, "GET", &full_route, "ktor", line);
            }

        // Exposed table operations: `Users.selectAll()`, `Users.insert {}`, `Users.update {}`, `Users.deleteWhere {}`, `Users.upsert {}`
        if !wctx.in_test && !receiver.is_empty() {
            let short_recv = receiver.rsplit('.').next().unwrap_or(receiver);
            let is_type_like = short_recv
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_uppercase())
                && !matches!(
                    short_recv,
                    "String"
                        | "Int"
                        | "Long"
                        | "Boolean"
                        | "List"
                        | "Map"
                        | "Set"
                        | "Array"
                        | "File"
                        | "Path"
                        | "Log"
                        | "Logger"
                );
            if is_type_like {
                let op = match method {
                    "selectAll" | "select" | "selectWhere" => Some(("SELECT", false)),
                    "insert" | "insertIgnore" | "insertAndGetId" | "batchInsert" => {
                        Some(("INSERT", true))
                    }
                    "update" => Some(("UPDATE", true)),
                    "deleteWhere" | "deleteAll" => Some(("DELETE", true)),
                    "upsert" => Some(("UPSERT", true)),
                    _ => None,
                };
                if let Some((op_name, is_write)) = op {
                    self.query_seq += 1;
                    let q_id = ids::query_id(
                        self.ctx.file_path,
                        &format!("exposed_{}_{}", line, self.query_seq),
                    );
                    self.pf.add_node(
                        ExtractedNode::new(&q_id, NodeKind::Query, format!("Exposed: {op_name} {short_recv}"))
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path)
                            .with_prop("engine", json!("Exposed"))
                            .with_prop("operation", json!(op_name))
                            .with_prop("line", json!(line)),
                    );
                    self.pf.add_edge(ExtractedEdge::new(
                        caller_id,
                        &q_id,
                        RelationshipKind::QueriesDb,
                    ));
                    let tid = ids::table_id(short_recv);
                    self.pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, short_recv)
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path),
                    );
                    let rel = if is_write {
                        RelationshipKind::WritesTo
                    } else {
                        RelationshipKind::ReadsFrom
                    };
                    self.pf.add_edge(ExtractedEdge::new(caller_id, &tid, rel));
                }
            }
        }

        // Koin DI bindings: `single { UserService(get()) }`, `singleOf(::UserService)`, `factory<Repo> { ... }`
        if self.has_koin_import
            && matches!(
                method,
                "single"
                    | "factory"
                    | "scoped"
                    | "viewModel"
                    | "worker"
                    | "singleOf"
                    | "factoryOf"
                    | "scopedOf"
                    | "viewModelOf"
            )
            && let Some(target) = extract_di_target_type(node, &args, src) {
                self.pf.add_unresolved(
                    UnresolvedRef::new(caller_id, target, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }

        // Kodein DI bindings: `bindSingleton<Iface> { Impl() }`
        if self.has_kodein_import
            && matches!(method, "bind" | "bindSingleton" | "bindProvider")
            && let Some(target) = extract_di_target_type(node, &args, src) {
                self.pf.add_unresolved(
                    UnresolvedRef::new(caller_id, target, RelationshipKind::DependsOn)
                        .with_line(line),
                );
            }

        // Retrofit `.create(MyApi::class.java)`
        if method == "create"
            && let Some(arg) = args.first()
                && let Some(cls) = arg.raw.split("::class").next().filter(|_| arg.raw.contains("::class")) {
                    let clean = cls.trim();
                    if !clean.is_empty() {
                        self.pf.add_unresolved(
                            UnresolvedRef::new(caller_id, clean, RelationshipKind::Calls)
                                .with_line(line),
                        );
                    }
                }

        // Flutter MethodChannel(messenger, "channel/name")
        if method == "MethodChannel"
            && let Some(ch_arg) = args.get(1) {
                let ch_name = ch_arg
                    .string_value
                    .clone()
                    .or_else(|| self.string_vars.get(ch_arg.raw.trim()).cloned());
                if let Some(ch) = ch_name.filter(|s| !s.is_empty()) {
                    let ep_id = ids::entrypoint_id(self.project_key, "channel", &ch);
                    self.pf.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::EntryPoint, format!("MethodChannel {ch}"))
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path)
                            .with_prop("kind", json!("channel"))
                            .with_prop("line", json!(line)),
                    );
                    self.pf
                        .add_edge(ExtractedEdge::new(caller_id, &ep_id, RelationshipKind::Exposes));
                }
            }

        // Kafka consumer `subscribe(listOf("orders"))` / `subscribe("orders")`
        if method == "subscribe" && !wctx.in_test
            && let Some(first) = args.first() {
                let topic = first
                    .string_value
                    .clone()
                    .or_else(|| extract_first_string_literal(first.raw))
                    .or_else(|| self.string_vars.get(first.raw.trim()).cloned());
                if let Some(t) = topic.filter(|s| !s.is_empty()) {
                    let tid = ids::topic_id("kafka", &t);
                    self.pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Topic, &t)
                            .with_prop("broker", json!("kafka")),
                    );
                    self.pf
                        .add_edge(ExtractedEdge::new(caller_id, &tid, RelationshipKind::Consumes));
                }
            }

        // Record CallSite for ExtensionRegistry
        self.semantics.calls.push(CallSite {
            receiver,
            method,
            full_callee,
            args,
            line,
            col,
            enclosing_id: caller_id.to_owned(),
        });

        false
    }

    pub(super) fn process_sql_annotations(
        &mut self,
        annotations: &[AnnotationInfo],
        fn_id: &str,
        type_ctx: Option<TypeCtx<'_>>,
        first_param_type: Option<&str>,
        line: u32,
    ) {
        for ann in annotations {
            let upper = ann.name.to_ascii_uppercase();
            let is_sql_ann = matches!(
                upper.as_str(),
                "QUERY"
                    | "SELECT"
                    | "INSERT"
                    | "UPDATE"
                    | "DELETE"
                    | "UPSERT"
                    | "SELECTPROVIDER"
                    | "INSERTPROVIDER"
                    | "UPDATEPROVIDER"
                    | "DELETEPROVIDER"
            );
            if !is_sql_ann {
                continue;
            }

            if upper.ends_with("PROVIDER") {
                self.query_seq += 1;
                let q_id = ids::query_id(
                    self.ctx.file_path,
                    &format!("mybatis_prov_{}_{}", line, self.query_seq),
                );
                let is_write = upper != "SELECTPROVIDER";
                self.pf.add_node(
                    ExtractedNode::new(&q_id, NodeKind::Query, format!("MyBatis: {upper}"))
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_prop("line", json!(line)),
                );
                self.pf
                    .add_edge(ExtractedEdge::new(fn_id, &q_id, RelationshipKind::QueriesDb));
                if let Some(ent) = type_ctx.and_then(|t| t.repository_entity) {
                    let tid = ids::table_id(ent);
                    self.pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, ent)
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path),
                    );
                    let rel = if is_write {
                        RelationshipKind::WritesTo
                    } else {
                        RelationshipKind::ReadsFrom
                    };
                    self.pf.add_edge(ExtractedEdge::new(fn_id, &tid, rel));
                }
                continue;
            }

            let sql_text = if !ann.string_args.is_empty() {
                Some(ann.string_args.join(" "))
            } else {
                None
            };

            if let Some(sql) = sql_text.filter(|s| !s.trim().is_empty()) {
                let normalized = normalize_mybatis_params(&sql);
                self.query_seq += 1;
                let q_id = ids::query_id(
                    self.ctx.file_path,
                    &format!("ann_sql_{}_{}", line, self.query_seq),
                );
                let q_name = if normalized.len() > 48 {
                    format!("SQL: {}...", &normalized[..48])
                } else {
                    format!("SQL: {normalized}")
                };
                self.pf.add_node(
                    ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
                        .with_path(self.ctx.file_path)
                        .with_file_path(self.ctx.file_path)
                        .with_prop("raw_sql", json!(normalized))
                        .with_prop("line", json!(line)),
                );
                self.pf
                    .add_edge(ExtractedEdge::new(fn_id, &q_id, RelationshipKind::QueriesDb));

                let ops = extract_sql_table_ops(&normalized);
                if !ops.is_empty() {
                    for op in ops {
                        let tid = ids::table_id(&op.table_name);
                        self.pf.add_node(
                            ExtractedNode::new(&tid, NodeKind::Table, &op.table_name)
                                .with_path(self.ctx.file_path)
                                .with_file_path(self.ctx.file_path),
                        );
                        let rel = if op.is_write {
                            RelationshipKind::WritesTo
                        } else {
                            RelationshipKind::ReadsFrom
                        };
                        self.pf.add_edge(ExtractedEdge::new(fn_id, &tid, rel));
                    }
                } else if let Some(ent) = type_ctx.and_then(|t| t.repository_entity) {
                    let tid = ids::table_id(ent);
                    let is_write = matches!(upper.as_str(), "INSERT" | "UPDATE" | "DELETE" | "UPSERT");
                    let rel = if is_write {
                        RelationshipKind::WritesTo
                    } else {
                        RelationshipKind::ReadsFrom
                    };
                    self.pf.add_edge(ExtractedEdge::new(fn_id, &tid, rel));
                }
            } else if matches!(upper.as_str(), "INSERT" | "UPDATE" | "DELETE" | "UPSERT") {
                // Room DAO CRUD annotation without raw SQL: infer entity from first parameter type
                let target_entity = first_param_type
                    .map(extract_inner_entity_type)
                    .filter(|s| !s.is_empty())
                    .or_else(|| type_ctx.and_then(|t| t.repository_entity).map(str::to_owned));
                if let Some(ent) = target_entity {
                    self.query_seq += 1;
                    let q_id = ids::query_id(
                        self.ctx.file_path,
                        &format!("room_{}_{}", line, self.query_seq),
                    );
                    self.pf.add_node(
                        ExtractedNode::new(&q_id, NodeKind::Query, format!("{upper} {ent}"))
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path)
                            .with_prop("engine", json!("Room"))
                            .with_prop("operation", json!(upper))
                            .with_prop("line", json!(line)),
                    );
                    self.pf
                        .add_edge(ExtractedEdge::new(fn_id, &q_id, RelationshipKind::QueriesDb));
                    let tid = ids::table_id(&ent);
                    self.pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Table, &ent)
                            .with_path(self.ctx.file_path)
                            .with_file_path(self.ctx.file_path),
                    );
                    self.pf
                        .add_edge(ExtractedEdge::new(fn_id, &tid, RelationshipKind::WritesTo));
                }
            }
        }
    }

    pub(super) fn visit_lambda_children(&mut self, call_node: Node<'_>, wctx: &WalkCtx<'_>) {
        let k = kinds();
        let mut cursor = call_node.walk();
        for child in call_node.children(&mut cursor) {
            let cid = child.kind_id();
            if cid == k.annotated_lambda || cid == k.lambda_literal {
                self.visit_children(child, wctx);
            }
        }
    }

    pub(super) fn emit_endpoint(
        &mut self,
        owner_id: &str,
        http_method: &str,
        route: &str,
        framework: &str,
        line: u32,
    ) {
        let ep_id = ids::endpoint_id(self.project_key, http_method, route);
        self.pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method} {route}"))
                .with_path(self.ctx.file_path)
                .with_file_path(self.ctx.file_path)
                .with_prop("http_method", json!(http_method))
                .with_prop("route", json!(route))
                .with_prop("framework", json!(framework))
                .with_prop("line", json!(line)),
        );
        self.pf
            .add_edge(ExtractedEdge::new(owner_id, &ep_id, RelationshipKind::Exposes));
    }
}
