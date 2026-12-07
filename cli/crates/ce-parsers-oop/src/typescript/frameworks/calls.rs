use super::*;

pub(super) fn apply_framework_calls(
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    flags: &ImportFlags,
    calls: &[CallSite<'_>],
    pf: &mut ParsedFile,
) {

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
            let eid = ids::entrypoint_id(project_name, "nestjs_bootstrap", "Bootstrap");
            pf.add_node(
                ExtractedNode::new(&eid, NodeKind::EntryPoint, "Bootstrap")
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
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
                    RelationshipKind::Triggers,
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
            let q_name = format!("TypeORM: {}:{}", call.full_callee, call.line);
            let q_id = ids::query_id(ctx.file_path, &q_name);
            pf.add_node(
                ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("engine", json!("TypeORM"))
                    .with_prop("method", json!(method))
                    .with_prop("start_line", json!(call.line)),
            );
            pf.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &q_id,
                RelationshipKind::QueriesDb,
            ));
            if let Some(tbl) = infer_table_from_repo_receiver(recv) {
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
                    | "exists"
                    | "existsBy"
                    | "save"
                    | "insert"
                    | "update"
                    | "upsert"
                    | "delete"
                    | "softDelete"
                    | "remove"
                    | "softRemove"
                    | "restore"
                    | "recover"
                    | "increment"
                    | "decrement"
            )
            && ["repo", "repository", "entitymanager", "datasource", "queryrunner", "typeorm"]
                .iter()
                .any(|h| recv_lower.contains(h))
        {
            let q_name = format!("TypeORM: {}:{}", call.full_callee, call.line);
            let q_id = ids::query_id(ctx.file_path, &q_name);
            pf.add_node(
                ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_prop("engine", json!("TypeORM"))
                    .with_prop("method", json!(method))
                    .with_prop("start_line", json!(call.line)),
            );
            pf.add_edge(ExtractedEdge::new(
                &call.enclosing_id,
                &q_id,
                RelationshipKind::QueriesDb,
            ));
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
                "angular_bootstrap",
                "Bootstrap",
                "angular",
                call.args.first().map(|a| clean_identifier(a.raw)),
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

// ============================================================================
// 3. AST-Level Structural Frameworks (Cloudflare Workers, Next.js, Remix, tRPC)
// ============================================================================

