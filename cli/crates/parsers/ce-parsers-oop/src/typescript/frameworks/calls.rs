use super::*;

pub(super) fn apply_framework_calls(
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    flags: &ImportFlags,
    calls: &[CallSite<'_>],
    pf: &mut ParsedFile,
) {
    let rabbit_queue_vars = if flags.rabbitmq {
        collect_rabbit_queue_var_bindings(ctx.source)
    } else {
        FxHashMap::default()
    };
    let pubsub_topic_fields = if flags.gcp_pubsub {
        collect_pubsub_topic_field_bindings(ctx.source)
    } else {
        FxHashMap::default()
    };

    for call in calls {
        let method = call.method;
        let recv = call.receiver;
        let recv_lower = recv.to_ascii_lowercase();

        // --- NestJS Bootstrap: NestFactory.create / createMicroservice / createApplicationContext ---
        if recv == "NestFactory"
            && matches!(
                method,
                "create" | "createMicroservice" | "createApplicationContext"
            )
        {
            let eid = ids::entrypoint_id(project_name, "Nest", "Bootstrap");
            pf.add_node(
                ExtractedNode::new(&eid, NodeKind::EntryPoint, "Bootstrap")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("entry_type", json!("main"))
                    .with_prop("entrypoint_kind", json!("nestjs_bootstrap"))
                    .with_prop("framework", json!("nestjs"))
                    .with_prop("bootstrap_method", json!(method))
                    .with_prop("start_line", json!(call.line)),
            );
            pf.add_edge(ExtractedEdge::new(
                file_id,
                &eid,
                RelationshipKind::HasEntrypoint,
            ));
            if call.enclosing_id != file_id {
                pf.add_edge(ExtractedEdge::new(
                    &eid,
                    &call.enclosing_id,
                    RelationshipKind::ImplementedBy,
                ));
            }
            if let Some(root_mod) = call.args.first().map(|a| clean_identifier(a.raw))
                && !root_mod.is_empty() {
                    pf.add_unresolved(
                        UnresolvedRef::new(&eid, root_mod, RelationshipKind::DependsOn)
                            .with_line(call.line),
                    );
                }
            continue;
        }

        // --- NestJS global prefix: app.setGlobalPrefix('api/v1', { exclude: [...] }) ---
        if method == "setGlobalPrefix"
            && let Some(first_arg) = call.args.first()
        {
            let prefix = first_arg
                .string_value
                .as_deref()
                .map(|s| s.trim_matches('/'))
                .filter(|s| !s.is_empty() && !s.contains("${"))
                .or_else(|| {
                    // Handle fallback expressions like `process.env.API_PREFIX || 'api/v1'`
                    first_arg.raw.rsplit(['|', '?']).next().and_then(|part| {
                        let t = part.trim();
                        if ((t.starts_with('\'') && t.ends_with('\''))
                            || (t.starts_with('"') && t.ends_with('"'))
                            || (t.starts_with('`') && t.ends_with('`')))
                            && !t.contains("${")
                        {
                            let s = t[1..t.len() - 1].trim_matches('/');
                            if !s.is_empty() { Some(s) } else { None }
                        } else {
                            None
                        }
                    })
                });
            if let Some(prefix) = prefix {
                let mut excludes: Vec<String> = Vec::new();
                if let Some(opts) = call.args.get(1) {
                    // Extract string literals inside `{ exclude: [ 'ping', { path: 'ping', ... } ] }`
                    let raw = opts.raw;
                    if raw.contains("exclude") {
                        let bytes = raw.as_bytes();
                        let mut i = 0;
                        while i < bytes.len() {
                            if bytes[i] == b'\'' || bytes[i] == b'"' {
                                let q = bytes[i];
                                i += 1;
                                let start = i;
                                while i < bytes.len() && bytes[i] != q {
                                    i += 1;
                                }
                                let val = raw[start..i].trim().trim_matches('/');
                                if !val.is_empty() && val.len() <= 80 {
                                    excludes.push(format!("/{val}"));
                                }
                            }
                            i += 1;
                        }
                    }
                }
                if let Some(file_node) = pf.nodes.iter_mut().find(|n| n.id == file_id) {
                    file_node.set_prop("global_route_prefix", json!(prefix));
                    if !excludes.is_empty() {
                        file_node.set_prop("global_route_prefix_excludes", json!(excludes));
                    }
                }
            }
            continue;
        }
        if matches!(method, "fetch" | "URL")
            && (recv.is_empty() || recv == "globalThis" || recv == "window" || recv == "self")
            && !ce_parsers_shared::is_test_file_path(ctx.file_path)
            && let Some(raw_url) = call.args.first().map(|a| {
                a.string_value
                    .as_deref()
                    .unwrap_or_else(|| a.raw.trim().trim_matches(|c| matches!(c, '`' | '\'' | '"')))
            })
        {
            if raw_url.starts_with("https://") || raw_url.starts_with("http://") {
                let url = raw_url.split("${").next().unwrap_or(raw_url);
                let host = url
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .split(['/', '?', '#', ':'])
                    .next()
                    .unwrap_or("");
                if host.contains('.')
                    && !host.eq_ignore_ascii_case("localhost")
                    && !host.starts_with("127.")
                    && !host.ends_with(".example.com")
                    && !host.eq_ignore_ascii_case("example.com")
                {
                    emit_external_service_call(
                        pf,
                        ctx.file_path,
                        &call.enclosing_id,
                        host,
                        "FETCH",
                        url,
                        call.line,
                    );
                }
                continue;
            } else if method == "fetch" {
                let rel_path = if let Some(rest) = raw_url.strip_prefix("${") {
                    rest.find('}').map_or("", |i| &rest[i + 1..])
                } else {
                    raw_url
                };
                let path_no_q = rel_path.split(['?', '#']).next().unwrap_or(rel_path);
                let is_api_route = path_no_q.starts_with("/api/")
                    || (path_no_q.starts_with('/')
                        && path_no_q.matches('/').count() >= 2
                        && !path_no_q.ends_with(".json")
                        && !path_no_q.ends_with(".svg")
                        && !path_no_q.ends_with(".png")
                        && !path_no_q.ends_with(".css")
                        && !path_no_q.ends_with(".js"));
                if is_api_route && path_no_q.len() <= 120 {
                    let fetch_verb = call
                        .args
                        .get(1)
                        .and_then(|opt| extract_fetch_options_method(opt.raw))
                        .unwrap_or("ANY");
                    emit_external_service_call(
                        pf,
                        ctx.file_path,
                        &call.enclosing_id,
                        &format!("fetch-route:{path_no_q}"),
                        fetch_verb,
                        raw_url,
                        call.line,
                    );
                    continue;
                }
            }
        }

        // --- Cloudflare Workers Service Bindings: env.<BINDING>.fetch(...) ---
        if method == "fetch"
            && let Some(binding) = extract_cf_service_binding(recv) {
                let url = call
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("cf-binding://{binding}"));
                if let Some(ext_id) = emit_external_service_call(
                    pf,
                    ctx.file_path,
                    &call.enclosing_id,
                    binding,
                    "FETCH",
                    &url,
                    call.line,
                ) && let Some(node) = pf.nodes.iter_mut().rev().find(|n| n.id == ext_id)
                {
                    node.set_prop("service_binding", json!(binding));
                    node.set_prop("framework", json!("cloudflare-workers"));
                }
                continue;
            }

        // --- NestJS CQRS Bus Dispatch: eventBus.publish(new FooEvent()), commandBus.execute(new FooCommand()) ---
        if matches!(method, "publish" | "publishAll" | "execute")
            && (flags.nestjs_cqrs
                || recv_lower.contains("eventbus")
                || recv_lower.contains("commandbus")
                || recv_lower.contains("querybus"))
        {
            if let Some(arg) = call.args.first()
                && let Some(ctor) = extract_new_constructor_name(arg.raw) {
                    let msg_kind = if recv_lower.contains("command") || ctor.ends_with("Command") {
                        "command"
                    } else if recv_lower.contains("query") || ctor.ends_with("Query") {
                        "query"
                    } else {
                        "event"
                    };
                    let mid = ids::message_id(msg_kind, ctor);
                    pf.add_node(
                        ExtractedNode::new(&mid, NodeKind::Message, ctor)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("message_kind", json!(msg_kind))
                            .with_prop("framework", json!("nestjs-cqrs"))
                            .with_prop("line", json!(call.line)),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &mid,
                        RelationshipKind::Publishes,
                    ));
                }
            continue;
        }

        // --- TypeORM: createQueryBuilder('alias') & repository ORM calls ---
        // Note: first argument to createQueryBuilder is a SQL alias, not a DB table name.
        if method == "createQueryBuilder" {
            let already_has_q = pf.nodes.iter().any(|n| {
                n.kind == NodeKind::Query
                    && n.prop("start_line").and_then(|v| v.as_u64()) == Some(call.line as u64)
            });
            if !already_has_q {
                let recv_clean = recv.trim();
                let q_name = if recv_clean.is_empty() {
                    format!("TypeORM: {}:{}", call.full_callee, call.line)
                } else {
                    format!("TypeORM: {recv_clean}.{method}:{}", call.line)
                };
                let q_id = ids::query_id(ctx.file_path, &q_name);
                let mut qn = ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("engine", json!("TypeORM"))
                    .with_prop("method", json!(method))
                    .with_prop("start_line", json!(call.line));
                if ce_parsers_shared::is_test_file_path(ctx.file_path) {
                    qn = qn.with_prop("is_test", json!(true));
                }
                pf.add_node(qn);
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &q_id,
                    RelationshipKind::QueriesDb,
                ));
            }
            if !ce_parsers_shared::is_test_file_path(ctx.file_path)
                && let Some(tbl) = infer_table_from_repo_receiver(recv)
            {
                let tid = ids::table_id(&tbl);
                pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Table, &tbl)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("orm", json!("typeorm"))
                        .with_prop("line", json!(call.line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &tid,
                    RelationshipKind::AccessesTable,
                ));
            }
            continue;
        }

        if flags.typeorm
            && matches!(
                method,
                "find"
                    | "findOne"
                    | "findOneBy"
                    | "findBy"
                    | "findAndCount"
                    | "findAndCountBy"
                    | "findOneOrFail"
                    | "findOneByOrFail"
                    | "count"
                    | "countBy"
                    | "exist"
                    | "exists"
                    | "existsBy"
                    | "save"
                    | "insert"
                    | "insertAndReturnOne"
                    | "insertAndReturnMany"
                    | "update"
                    | "updateAndReturnOne"
                    | "upsert"
                    | "delete"
                    | "softDelete"
                    | "remove"
                    | "softRemove"
                    | "restore"
                    | "clear"
            )
            && ["repo", "repository", "manager", "datasource", "queryrunner", "typeorm"]
                .iter()
                .any(|h| recv_lower.contains(h))
        {
            let already_has_q = pf.nodes.iter().any(|n| {
                n.kind == NodeKind::Query
                    && n.prop("start_line").and_then(|v| v.as_u64()) == Some(call.line as u64)
            });
            if !already_has_q {
                let recv_clean = recv.trim();
                let q_name = if recv_clean.is_empty() {
                    format!("TypeORM: {}:{}", call.full_callee, call.line)
                } else {
                    format!("TypeORM: {recv_clean}.{method}:{}", call.line)
                };
                let q_id = ids::query_id(ctx.file_path, &q_name);
                let mut qn = ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("engine", json!("TypeORM"))
                    .with_prop("method", json!(method))
                    .with_prop("start_line", json!(call.line));
                if ce_parsers_shared::is_test_file_path(ctx.file_path) {
                    qn = qn.with_prop("is_test", json!(true));
                }
                pf.add_node(qn);
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &q_id,
                    RelationshipKind::QueriesDb,
                ));
            }
        }

        if matches!(
            method,
            "getRepository" | "getCustomRepository" | "getTreeRepository" | "getMongoRepository"
        ) {
            if let Some(arg) = call.args.first() {
                let entity = arg
                    .string_value
                    .as_deref()
                    .unwrap_or_else(|| clean_identifier(arg.raw));
                if !entity.is_empty() {
                    pf.add_unresolved(
                        UnresolvedRef::new(&call.enclosing_id, entity, RelationshipKind::UsesType)
                            .with_line(call.line),
                    );
                }
            }
            continue;
        }

        // --- Sequelize: sequelize.define('table_name', ...) & Model.init(..., { tableName: '...' }) ---
        if method == "define" && (flags.sequelize || recv_lower.contains("sequelize")) {
            let table_name = call
                .args
                .get(2)
                .and_then(|a| extract_object_prop_from_raw(a.raw, "tableName"))
                .or_else(|| {
                    call.args
                        .first()
                        .and_then(|a| a.string_value.clone())
                });
            if let Some(tbl) = table_name.filter(|s| !s.is_empty()) {
                emit_orm_table_mapping(
                    pf,
                    ctx.file_path,
                    &call.enclosing_id,
                    file_id,
                    &tbl,
                    &tbl,
                    "sequelize",
                    None,
                    call.line,
                );
            }
            continue;
        }

        if method == "init" && call.args.len() >= 2 {
            let opts_raw = call.args[1].raw;
            if flags.sequelize || opts_raw.contains("tableName") || opts_raw.contains("sequelize") {
                let table_name = extract_object_prop_from_raw(opts_raw, "tableName")
                    .or_else(|| extract_object_prop_from_raw(opts_raw, "modelName"))
                    .or_else(|| {
                        let model = clean_identifier(recv);
                        (!model.is_empty()).then(|| model.to_owned())
                    });
                if let Some(tbl) = table_name.filter(|s| !s.is_empty()) {
                    emit_orm_table_mapping(
                        pf,
                        ctx.file_path,
                        &call.enclosing_id,
                        file_id,
                        &tbl,
                        clean_identifier(recv),
                        "sequelize",
                        None,
                        call.line,
                    );
                }
                continue;
            }
        }

        // --- Pothos GraphQL: builder.queryField / mutationField / subscriptionField ---
        if matches!(method, "queryField" | "mutationField" | "subscriptionField")
            && (flags.pothos || recv_lower.contains("builder"))
        {
            if let Some(field_name) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty())
            {
                let op = match method {
                    "mutationField" => "MUTATION",
                    "subscriptionField" => "SUBSCRIPTION",
                    _ => "QUERY",
                };
                let route = format!("/{field_name}");
                let ep_id = ids::endpoint_id(project_name, op, &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{op} {route}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("http_method", json!(op))
                        .with_prop("protocol", json!("GraphQL"))
                        .with_prop("graphql_field", json!(field_name))
                        .with_prop("framework", json!("pothos-graphql"))
                        .with_prop("line", json!(call.line)),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
            }
            continue;
        }

        // --- GraphQL Yoga / Apollo Server ---
        if matches!(method, "createYoga" | "createSchema" | "ApolloServer")
            && flags.graphql_server
        {
            let ep_id = ids::endpoint_id(project_name, "GRAPHQL", "/graphql");
            pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::Endpoint, "GRAPHQL /graphql")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("http_method", json!("GRAPHQL"))
                    .with_prop("protocol", json!("GraphQL"))
                    .with_prop("route", json!("/graphql"))
                    .with_prop("framework", json!("graphql-server"))
                    .with_prop("line", json!(call.line)),
            );
            pf.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &ep_id,
                RelationshipKind::Exposes,
            ));
            continue;
        }

        // --- tRPC Client Calls ---
        if matches!(
            method,
            "useQuery" | "useMutation" | "useSuspenseQuery" | "mutate" | "mutateAsync"
        ) && (flags.trpc || recv_lower.contains("trpc"))
            && recv_lower.contains("trpc")
        {
            let route = recv.split_once('.').map(|(_, r)| r).unwrap_or(recv);
            if !route.is_empty() {
                pf.add_unresolved(
                    UnresolvedRef::new(
                        &call.enclosing_id,
                        format!("trpc:{route}"),
                        RelationshipKind::CallsEndpoint,
                    )
                    .with_line(call.line),
                );
            }
            continue;
        }

        // --- Angular Bootstrap ---
        if matches!(method, "bootstrapApplication" | "bootstrapModule")
            && (flags.angular || recv_lower.contains("platformbrowser"))
        {
            emit_frontend_entrypoint(
                pf,
                ctx.file_path,
                project_name,
                file_id,
                &call.enclosing_id,
                "Angular",
                "Bootstrap",
                "angular",
                call.args.first().map(|a| clean_identifier(a.raw)),
                call.line,
            );
            continue;
        }

        // --- Vite / Vitest defineConfig ---
        if method == "defineConfig" && flags.vite {
            emit_frontend_entrypoint(
                pf,
                ctx.file_path,
                project_name,
                file_id,
                &call.enclosing_id,
                "Vite",
                "Config",
                "vite",
                None,
                call.line,
            );
            continue;
        }

        // --- Vue Root / defineComponent ---
        if matches!(method, "createApp" | "createSSRApp") && flags.vue {
            emit_frontend_entrypoint(
                pf,
                ctx.file_path,
                project_name,
                file_id,
                &call.enclosing_id,
                "vue_root",
                "Vue:Root",
                "vue",
                call.args.first().map(|a| clean_identifier(a.raw)),
                call.line,
            );
            continue;
        }

        if method == "defineComponent" && flags.vue {
            if let Some(comp_name) = call
                .args
                .first()
                .and_then(|a| extract_object_prop_from_raw(a.raw, "name"))
                .filter(|s| !s.is_empty())
            {
                let tid = ids::type_id(ctx.file_path, &comp_name);
                pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Type, &comp_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("type_kind", json!("component"))
                        .with_prop("framework", json!("vue"))
                        .with_prop("line", json!(call.line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    file_id,
                    &tid,
                    RelationshipKind::DeclaresType,
                ));
            }
            continue;
        }

        // --- Svelte Mount ---
        if matches!(method, "mount" | "hydrate") && flags.svelte {
            emit_frontend_entrypoint(
                pf,
                ctx.file_path,
                project_name,
                file_id,
                &call.enclosing_id,
                "svelte_mount",
                "Svelte:Mount",
                "svelte",
                call.args.first().map(|a| clean_identifier(a.raw)),
                call.line,
            );
            continue;
        }

        // --- React Root ---
        if (matches!(method, "createRoot" | "hydrateRoot")
            || (method == "render" && recv_lower.contains("reactdom")))
            && (flags.react || recv_lower.contains("reactdom")) {
                emit_frontend_entrypoint(
                    pf,
                    ctx.file_path,
                    project_name,
                    file_id,
                    &call.enclosing_id,
                    "react_root",
                    "React:Root",
                    "react",
                    None,
                    call.line,
                );
                continue;
            }

        // --- Socket.IO `.on('<event>', ...)` (`SocketIoLibraryParser.cs`) ---
        if flags.socketio
            && method == "on"
            && let Some(event) = call.args.first().and_then(resolve_string_or_template_arg)
            && !event.is_empty()
        {
            let ep_id = ids::endpoint_id(project_name, "WS", &event);
            if !pf.nodes.iter().any(|n| n.id == ep_id) {
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("WS:{event}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("http_method", json!("WS"))
                        .with_prop("protocol", json!("WS"))
                        .with_prop("route", json!(event))
                        .with_prop("framework", json!("socketio"))
                        .with_prop("line", json!(call.line)),
                );
            }
            pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
            if call.enclosing_id != file_id {
                pf.add_edge(ExtractedEdge::new(
                    &call.enclosing_id,
                    &ep_id,
                    RelationshipKind::Exposes,
                ));
            }
        }

        // --- Fastify `<obj>.get|post|put|delete|patch|options|head|all(...)` (`FastifyLibraryParser.cs`) ---
        if flags.fastify
            && !recv.is_empty()
            && !is_non_fastify_client_or_store_receiver(&recv_lower)
            && let Some(http_method) = fastify_http_method(method)
        {
            let raw_route = call
                .args
                .first()
                .and_then(resolve_string_or_template_arg)
                .unwrap_or_else(|| "/".to_owned());
            if !is_outbound_url_candidate(&raw_route) {
                let route = if raw_route.is_empty() {
                    "/".to_owned()
                } else if raw_route.starts_with('/') {
                    raw_route
                } else {
                    format!("/{raw_route}")
                };
                let ep_id = ids::endpoint_id(project_name, http_method, &route);
                if !pf.nodes.iter().any(|n| n.id == ep_id) {
                    pf.add_node(
                        ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method}:{route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("http_method", json!(http_method))
                            .with_prop("protocol", json!("REST"))
                            .with_prop("route", json!(route))
                            .with_prop("framework", json!("fastify"))
                            .with_prop("line", json!(call.line)),
                    );
                }
                pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if call.enclosing_id != file_id {
                    pf.add_edge(ExtractedEdge::new(
                        &call.enclosing_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
        }

        // --- GCP Pub/Sub, RabbitMQ & BullMQ (`GcpLibraryParser.cs`, `RabbitMqLibraryParser.cs`, `BullMqLibraryParser.cs`) ---
        if flags.gcp_pubsub {
            apply_gcp_pubsub_call(
                ctx.file_path,
                ctx.source,
                call,
                &recv_lower,
                &pubsub_topic_fields,
                pf,
            );
        }
        if flags.rabbitmq {
            apply_rabbitmq_call(ctx.file_path, call, &recv_lower, &rabbit_queue_vars, pf);
        }
        if flags.bullmq
            && matches!(method, "add" | "addBulk")
            && !recv.is_empty()
        {
            let clean_recv = recv.strip_prefix("this.").unwrap_or(recv).trim();
            if (clean_recv.eq_ignore_ascii_case("queue")
                || (clean_recv.ends_with("Queue") && !clean_recv.ends_with("Service")))
                && call.args.first().and_then(|a| a.string_value.as_deref()).is_none()
            {
                emit_concrete_ts_topic(
                    pf,
                    ctx.file_path,
                    &call.enclosing_id,
                    "bullmq",
                    clean_recv,
                    RelationshipKind::Publishes,
                );
            }
        }

        // --- VS Code Extension Commands ---
        if matches!(method, "registerCommand" | "registerTextEditorCommand")
            && (flags.vscode || recv_lower.contains("commands"))
            && let Some(cmd_id) = call
                .args
                .first()
                .and_then(|a| a.string_value.as_deref())
                .filter(|s| !s.is_empty())
            {
                let eid = ids::entrypoint_id(project_name, "vscode_command", cmd_id);
                pf.add_node(
                    ExtractedNode::new(&eid, NodeKind::EntryPoint, cmd_id)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("entrypoint_kind", json!("vscode_command"))
                        .with_prop("framework", json!("vscode"))
                        .with_prop("command_id", json!(cmd_id))
                        .with_prop("line", json!(call.line))
                        .with_prop("start_line", json!(call.line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    file_id,
                    &eid,
                    RelationshipKind::HasEntrypoint,
                ));
                if let Some(handler_raw) = call.args.get(1).map(|a| clean_identifier(a.raw))
                    && !handler_raw.is_empty() && !handler_raw.contains('(') {
                        pf.add_unresolved(
                            UnresolvedRef::new(&eid, handler_raw, RelationshipKind::Triggers)
                                .with_line(call.line),
                        );
                    }
            }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_frontend_entrypoint(
    pf: &mut ParsedFile,
    file_path: &str,
    project_name: &str,
    file_id: &str,
    enclosing_id: &str,
    kind: &str,
    name: &str,
    framework: &str,
    root_component: Option<&str>,
    line: u32,
) {
    let eid = ids::entrypoint_id(project_name, kind, name);
    pf.add_node(
        ExtractedNode::new(&eid, NodeKind::EntryPoint, name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("entry_type", json!(kind))
            .with_prop("entrypoint_kind", json!(kind))
            .with_prop("framework", json!(framework))
            .with_prop("start_line", json!(line)),
    );
    pf.add_edge(ExtractedEdge::new(
        file_id,
        &eid,
        RelationshipKind::HasEntrypoint,
    ));
    if enclosing_id != file_id {
        pf.add_edge(ExtractedEdge::new(
            &eid,
            enclosing_id,
            RelationshipKind::Triggers,
        ));
    }
    if let Some(comp) = root_component.filter(|c| !c.is_empty() && *c != "undefined") {
        pf.add_unresolved(
            UnresolvedRef::new(&eid, comp, RelationshipKind::Triggers).with_line(line),
        );
    }
}

const FASTIFY_HTTP_METHODS: &[(&str, &str)] = &[
    ("get", "GET"),
    ("post", "POST"),
    ("put", "PUT"),
    ("delete", "DELETE"),
    ("patch", "PATCH"),
    ("options", "OPTIONS"),
    ("head", "HEAD"),
    ("all", "ALL"),
];

fn fastify_http_method(method: &str) -> Option<&'static str> {
    FASTIFY_HTTP_METHODS
        .iter()
        .find(|&&(m, _)| m.eq_ignore_ascii_case(method))
        .map(|&(_, upper)| upper)
}

const NON_FASTIFY_RECEIVER_TOKENS: &[&str] = &[
    "axios",
    "http",
    "apiclient",
    "repository",
    "redis",
    "cache",
];

fn is_non_fastify_client_or_store_receiver(recv_lower: &str) -> bool {
    let clean = recv_lower.trim_matches(|c| matches!(c, '(' | ')' | ' '));
    let leaf = clean.rsplit('.').next().unwrap_or(clean);
    NON_FASTIFY_RECEIVER_TOKENS
        .iter()
        .any(|t| clean.contains(t))
        || leaf == "api"
        || leaf == "client"
        || leaf.ends_with("client")
        || leaf.ends_with("repo")
}

fn is_outbound_url_candidate(raw_route: &str) -> bool {
    let low = raw_route.to_ascii_lowercase();
    low.contains("http://")
        || low.contains("https://")
        || low.contains("_url}")
        || low.contains("host}")
}

fn resolve_string_or_template_arg(arg: &ce_parsers_shared::CallArg<'_>) -> Option<String> {
    if let Some(ref s) = arg.string_value {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_owned());
        }
    }
    let raw = arg.raw.trim();
    if raw.len() >= 2
        && ((raw.starts_with('`') && raw.ends_with('`'))
            || (raw.starts_with('\'') && raw.ends_with('\''))
            || (raw.starts_with('"') && raw.ends_with('"')))
    {
        let inner = raw[1..raw.len() - 1].trim();
        if !inner.is_empty() {
            return Some(inner.to_owned());
        }
    }
    None
}

fn extract_fetch_options_method(raw_opts: &str) -> Option<&'static str> {
    let idx = raw_opts.find("method")?;
    let after = raw_opts[idx + 6..].trim_start();
    let rest = after.strip_prefix(':')?.trim_start();
    let unq = rest
        .trim_start_matches(['\'', '"', '`'])
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()?;
    match ce_ontology::EndpointVerb::from_token_ci(unq) {
        Some(v) => Some(v.as_str()),
        None => None,
    }
}

fn apply_gcp_pubsub_call(
    file_path: &str,
    source: &str,
    call: &CallSite<'_>,
    recv_lower: &str,
    pubsub_topic_fields: &FxHashMap<String, String>,
    pf: &mut ParsedFile,
) {
    let m = call.method;
    let recv_leaf = call
        .receiver
        .strip_prefix("this.")
        .unwrap_or(call.receiver)
        .trim();
    if m == "topic" && !recv_lower.is_empty() {
        let has_exists_check = source.contains(".exists(");
        if !has_exists_check && let Some(arg) = call.args.first() {
            emit_ts_topic_or_symbolic(pf, file_path, &call.enclosing_id, "gcp", arg, RelationshipKind::Publishes, call.line);
        }
    } else if matches!(m, "publishMessage" | "publish") && !recv_lower.is_empty() {
        if let Some(bound_expr) = pubsub_topic_fields.get(recv_leaf) {
            emit_ts_topic_expr(pf, file_path, &call.enclosing_id, "gcp", bound_expr, RelationshipKind::Publishes, call.line);
        } else if let Some(arg0) = call.args.first() {
            let raw0 = arg0.raw.trim();
            if raw0.starts_with('{') {
                if let Some(tp_expr) = extract_raw_obj_field(raw0, "topicName")
                    .or_else(|| extract_raw_obj_field(raw0, "topic"))
                {
                    emit_ts_topic_expr(pf, file_path, &call.enclosing_id, "gcp", tp_expr, RelationshipKind::Publishes, call.line);
                } else if !call.receiver.starts_with("this.") && !recv_leaf.is_empty() {
                    emit_ts_topic_expr(
                        pf,
                        file_path,
                        &call.enclosing_id,
                        "gcp",
                        &format!("$param_recv:{recv_leaf}"),
                        RelationshipKind::Publishes,
                        call.line,
                    );
                }
            } else if call.args.len() >= 2
                && arg0.string_value.is_none()
                && (call.args[1].string_value.is_some()
                    || matches!(
                        raw0,
                        "message" | "msg" | "payload" | "data" | "body" | "event"
                    ))
            {
                emit_ts_topic_or_symbolic(pf, file_path, &call.enclosing_id, "gcp", &call.args[1], RelationshipKind::Publishes, call.line);
            } else {
                emit_ts_topic_or_symbolic(pf, file_path, &call.enclosing_id, "gcp", arg0, RelationshipKind::Publishes, call.line);
            }
        }
    } else if matches!(
        m,
        "subscribeToMessages"
            | "initSubscription"
            | "listenSubscription"
            | "createSubscription"
            | "subscription"
    ) && !recv_lower.is_empty()
    {
        if matches!(m, "subscription" | "createSubscription")
            && let Some(bound_expr) = pubsub_topic_fields.get(recv_leaf)
        {
            emit_ts_topic_expr(pf, file_path, &call.enclosing_id, "gcp", bound_expr, RelationshipKind::Consumes, call.line);
        } else if m == "initSubscription"
            && call
                .args
                .first()
                .is_none_or(|a| a.raw.contains("=>") || a.raw.starts_with("function"))
        {
            emit_ts_topic_expr(
                pf,
                file_path,
                &call.enclosing_id,
                "gcp",
                "this.config.receiveTopicName",
                RelationshipKind::Consumes,
                call.line,
            );
        } else if let Some(arg0) = call.args.first() {
            emit_ts_topic_or_symbolic(pf, file_path, &call.enclosing_id, "gcp", arg0, RelationshipKind::Consumes, call.line);
        }
    } else if (matches!(m, "forRootWithAuthFile" | "forRoot" | "register")
        || call.full_callee.to_ascii_lowercase().contains("pubsubmodule"))
        && let Some(arg0) = call.args.first()
    {
        for t_expr in extract_declarative_pubsub_module_topics(arg0.raw) {
            emit_ts_topic_expr(
                pf,
                file_path,
                &call.enclosing_id,
                "gcp",
                t_expr,
                RelationshipKind::Consumes,
                call.line,
            );
        }
    }
}

fn extract_declarative_pubsub_module_topics(raw_arg: &str) -> Vec<&str> {
    let Some(idx) = raw_arg.find("topics:") else {
        return Vec::new();
    };
    let after = &raw_arg[idx + "topics:".len()..];
    let mut out = Vec::new();
    for line in after.lines() {
        let trimmed = line.trim();
        for prefix in ["name:", "topic:", "subscriptions:", "subscription:"] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                let val = rest
                    .trim()
                    .trim_end_matches(',')
                    .trim()
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .trim();
                if !val.is_empty() && !val.starts_with('{') {
                    for item in val.split(',') {
                        let it = item.trim();
                        if !it.is_empty() {
                            out.push(it);
                        }
                    }
                }
            }
        }
    }
    out
}

fn collect_pubsub_topic_field_bindings(source: &str) -> FxHashMap<String, String> {
    let mut map = FxHashMap::default();
    for line in source.lines() {
        let marker = if let Some(i) = line.find(".topic(") {
            Some((i, ".topic(".len()))
        } else {
            line.find("getPubSubTopic(")
                .map(|i| (i, "getPubSubTopic(".len()))
        };
        let Some((tp_idx, m_len)) = marker else {
            continue;
        };
        let lhs = line[..tp_idx].trim();
        let Some(eq_idx) = lhs.rfind('=') else {
            continue;
        };
        let raw_var = lhs[..eq_idx].trim();
        let var_name = raw_var
            .strip_prefix("this.")
            .or_else(|| {
                raw_var
                    .rsplit(|c: char| c.is_whitespace() || c == ',' || c == '(')
                    .next()
            })
            .unwrap_or("")
            .trim();
        let after_paren = &line[tp_idx + m_len..];
        let arg0 = after_paren.split([',', ')']).next().unwrap_or("").trim();
        if !var_name.is_empty() && !arg0.is_empty() {
            map.insert(var_name.to_owned(), arg0.to_owned());
        }
    }
    map
}

fn apply_rabbitmq_call(
    file_path: &str,
    call: &CallSite<'_>,
    recv_lower: &str,
    rabbit_queue_vars: &FxHashMap<String, String>,
    pf: &mut ParsedFile,
) {
    let m = call.method;
    if matches!(m, "sendToQueue" | "sendToExchange") {
        if let Some(arg0) = call.args.first() {
            if arg0.string_value.is_none()
                && let Some((_, rhs)) = arg0
                    .raw
                    .split_once("??")
                    .or_else(|| arg0.raw.split_once("||"))
            {
                let rhs_t = rhs.trim();
                if rhs_t.len() >= 3
                    && ((rhs_t.starts_with('\'') && rhs_t.ends_with('\''))
                        || (rhs_t.starts_with('"') && rhs_t.ends_with('"')))
                {
                    emit_concrete_ts_topic(
                        pf,
                        file_path,
                        &call.enclosing_id,
                        "rabbitmq",
                        &rhs_t[1..rhs_t.len() - 1],
                        RelationshipKind::Publishes,
                    );
                    return;
                }
            }
            emit_ts_topic_or_symbolic(pf, file_path, &call.enclosing_id, "rabbitmq", arg0, RelationshipKind::Publishes, call.line);
        }
    } else if m == "publish" && call.args.len() >= 2 {
        emit_ts_topic_or_symbolic(pf, file_path, &call.enclosing_id, "rabbitmq", &call.args[1], RelationshipKind::Publishes, call.line);
    } else if matches!(m, "consume" | "subscribe")
        || (matches!(m, "assertQueue" | "createQueue")
            && (m == "assertQueue"
                || recv_lower.contains("rabbit")
                || recv_lower.contains("amqp")
                || recv_lower.contains("channel")
                || recv_lower.contains("bus")))
    {
        if let Some(arg0) = call.args.first() {
            emit_ts_topic_or_symbolic(pf, file_path, &call.enclosing_id, "rabbitmq", arg0, RelationshipKind::Consumes, call.line);
        }
    } else if matches!(m, "send" | "listen") {
        let leaf = call.receiver.rsplit('.').next().unwrap_or(call.receiver).trim();
        if let Some(q_expr) = rabbit_queue_vars.get(leaf) {
            let rel = if m == "send" {
                RelationshipKind::Publishes
            } else {
                RelationshipKind::Consumes
            };
            emit_ts_topic_expr(pf, file_path, &call.enclosing_id, "rabbitmq", q_expr, rel, call.line);
        }
    }
}

fn collect_rabbit_queue_var_bindings(source: &str) -> FxHashMap<String, String> {
    let mut map = FxHashMap::default();
    for line in source.lines() {
        let Some(cq_idx) = line.find(".createQueue(").or_else(|| line.find(".assertQueue(")) else {
            continue;
        };
        let lhs = line[..cq_idx].trim();
        let Some(eq_idx) = lhs.rfind('=') else {
            continue;
        };
        let var_part = lhs[..eq_idx].trim();
        let var_name = var_part
            .rsplit(|c: char| c.is_whitespace() || c == ',' || c == '(')
            .next()
            .unwrap_or("")
            .trim();
        let after_paren = &line[cq_idx + ".createQueue(".len()..];
        let arg0 = after_paren.split([',', ')']).next().unwrap_or("").trim();
        if !var_name.is_empty() && !arg0.is_empty() {
            map.insert(var_name.to_owned(), arg0.to_owned());
        }
    }
    map
}

fn extract_raw_obj_field<'a>(raw_obj: &'a str, key: &str) -> Option<&'a str> {
    let idx = raw_obj.find(key)?;
    let after = raw_obj[idx + key.len()..].trim_start();
    if let Some(rest) = after.strip_prefix(':') {
        let val = rest.split([',', '}', '\n']).next()?.trim();
        return (!val.is_empty()).then_some(val);
    }
    // Shorthand `{ topicName, data }`
    if after.starts_with(',') || after.starts_with('}') || after.is_empty() {
        return Some(&raw_obj[idx..idx + key.len()]);
    }
    None
}

fn emit_ts_topic_or_symbolic(
    pf: &mut ParsedFile,
    file_path: &str,
    enclosing_id: &str,
    broker: &str,
    arg: &ce_parsers_shared::CallArg<'_>,
    rel: RelationshipKind,
    line: u32,
) {
    if let Some(lit) = arg.string_value.as_deref().map(str::trim).filter(|s| !s.is_empty() && !s.contains("${")) {
        emit_concrete_ts_topic(pf, file_path, enclosing_id, broker, lit, rel);
    } else {
        emit_ts_topic_expr(pf, file_path, enclosing_id, broker, arg.raw.trim(), rel, line);
    }
}

fn emit_ts_topic_expr(
    pf: &mut ParsedFile,
    file_path: &str,
    enclosing_id: &str,
    broker: &str,
    raw_expr: &str,
    rel: RelationshipKind,
    line: u32,
) {
    let trimmed = raw_expr.trim();
    if trimmed.is_empty() || trimmed.len() > 160 {
        return;
    }
    if ((trimmed.starts_with('\'') && trimmed.ends_with('\''))
        || (trimmed.starts_with('"') && trimmed.ends_with('"'))
        || (trimmed.starts_with('`') && trimmed.ends_with('`')))
        && trimmed.len() >= 2
        && !trimmed.contains("${")
    {
        let lit = trimmed[1..trimmed.len() - 1].trim();
        if !lit.is_empty() {
            emit_concrete_ts_topic(pf, file_path, enclosing_id, broker, lit, rel);
        }
        return;
    }
    // Unwrap `configService.getString(EnvEnum.GOOGLE_SUBSCRIPTION_NAME)` -> `EnvEnum.GOOGLE_SUBSCRIPTION_NAME`
    let expr = unwrap_config_getter_expr(trimmed);
    let sym_name = format!("$sym:{file_path}:{line}:{expr}");
    let tid = ids::topic_id(broker, &sym_name);
    if !pf.nodes.iter().any(|n| n.id == tid) {
        pf.add_node(
            ExtractedNode::new(&tid, NodeKind::Topic, &sym_name)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_prop("broker", json!(broker))
                .with_prop("symbolic_topic_expr", json!(expr))
                .with_prop("line", json!(line)),
        );
    }
    pf.add_edge(
        ExtractedEdge::new(enclosing_id, &tid, rel)
            .with_prop("line", json!(line)),
    );
}

fn unwrap_config_getter_expr(expr: &str) -> &str {
    for needle in [".getString(", ".get(", ".getOrThrow("] {
        if let Some(idx) = expr.find(needle) {
            let after = &expr[idx + needle.len()..];
            if let Some(end) = after.find([',', ')']) {
                let inner = after[..end].trim();
                if !inner.is_empty() {
                    return inner;
                }
            }
        }
    }
    expr
}

fn emit_concrete_ts_topic(
    pf: &mut ParsedFile,
    file_path: &str,
    enclosing_id: &str,
    broker: &str,
    topic: &str,
    rel: RelationshipKind,
) {
    if topic.is_empty() || topic.contains('/') || topic.contains(' ') || topic.len() > 120 {
        return;
    }
    let tid = ids::topic_id(broker, topic);
    if !pf.nodes.iter().any(|n| n.id == tid) {
        pf.add_node(
            ExtractedNode::new(&tid, NodeKind::Topic, topic)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_prop("broker", json!(broker)),
        );
    }
    pf.add_edge(ExtractedEdge::new(enclosing_id, &tid, rel));
}

// ============================================================================
// 3. AST-Level Structural Frameworks (Cloudflare Workers, Next.js, Remix, tRPC)
// ============================================================================

