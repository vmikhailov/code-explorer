//! TypeScript / JavaScript framework-specific semantic extraction and `.graphql` / `.gql` parser.
//!
//! Covers:
//! 1. **NestJS**: `@Controller` + HTTP route decorators, `@SubscribeMessage`, `@Query`/`@Mutation`/
//!    `@Subscription`, `@GrpcMethod`, `@EventPattern`/`@MessagePattern`/`@RabbitSubscribe`/
//!    `@Process`/`@OnEvent`, `@Cron`/`@Interval`/`@Timeout`, CQRS (`@CommandHandler`/
//!    `@QueryHandler`/`@EventsHandler` + bus dispatch), and `NestFactory.create*` bootstraps.
//! 2. **Cloudflare Workers**: `export default { fetch, queue, scheduled, email, tail }` handlers
//!    and `env.<BINDING>.fetch(...)` Service Binding calls.
//! 3. **TypeORM & Sequelize**: `@Entity`/`@ViewEntity`/`@Table` class-to-`Table` mappings,
//!    `@InjectRepository`, `sequelize.define(...)`, `Model.init(...)`, `createQueryBuilder(...)`,
//!    and `getRepository(...)`.
//! 4. **Routing-Controllers, tRPC, Next.js, Remix, GraphQL (Pothos / Apollo / Yoga)**.
//! 5. **Angular, Vue, Svelte, React, and VS Code extensions**.
//! 6. **`GraphQLParser`**: dedicated `LanguageParser` for `.graphql` and `.gql` schemas & operations.

mod ast;
mod calls;
mod graphql;
#[cfg(test)]
mod tests;

pub use graphql::GraphQLParser;
use ast::*;
use calls::*;

use ce_parsers_shared::{
    CallSite, DecoratorSite, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext,
    ParseResult, ParsedFile, RelationshipKind, UnresolvedRef, emit_external_service_call,
    extract_file_node, ids, is_test_file_path, line_range, node_text, node_text_trimmed,
    normalize_http_route, start_position_1based, walk_preorder,
};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;
use tree_sitter::{Node, Tree};

// ============================================================================
// Public Entry Point: apply_ts_frameworks
// ============================================================================

/// Applies framework-specific semantic extraction (NestJS, Cloudflare Workers, TypeORM,
/// Sequelize, Routing-Controllers, tRPC, Next.js, Remix, GraphQL builders, Angular/Vue/Svelte/
/// React/VS Code) on top of the core TypeScript/JavaScript AST pass.
#[allow(clippy::too_many_arguments)]
pub fn apply_ts_frameworks(
    tree: &Tree,
    source: &str,
    ctx: &ParseContext<'_>,
    imports: &[String],
    calls: &[CallSite<'_>],
    decorators: &[DecoratorSite<'_>],
    is_test: bool,
    pf: &mut ParsedFile,
) {
    if is_test {
        return;
    }

    let project_name = ctx.project_name.unwrap_or("default");
    let file_id = ctx.file_id();
    let flags = ImportFlags::from_imports(imports, ctx.project_packages);

    // 1. Decorators: NestJS, Routing-Controllers, TypeORM, Sequelize, Angular, GraphQL decorators.
    if !decorators.is_empty() {
        apply_decorators(ctx, project_name, &file_id, &flags, decorators, pf);
    }

    // 2. Call-site framework patterns: NestFactory, CQRS bus, Cloudflare service bindings,
    //    TypeORM query builders / getRepository, Sequelize define/init, Pothos/Apollo/Yoga,
    //    tRPC client, Angular/Vue/Svelte/React bootstraps, VS Code commands.
    if !calls.is_empty() {
        apply_framework_calls(ctx, project_name, &file_id, &flags, calls, pf);
    }

    // 3. AST-level structural patterns:
    //    - Cloudflare Workers `export default { fetch, queue, scheduled }`
    //    - Next.js App Router / Pages API route handlers
    //    - Remix / React Router `loader` / `action`
    //    - tRPC router procedure definitions (`foo: publicProcedure.query(...)`)
    //    - Express / Fastify / Hono / Koa cross-file router mount prefixes (`app.use('/api', router)`)
    apply_ast_frameworks(tree, source, ctx, project_name, &file_id, &flags, calls, pf);
}

// ============================================================================
// Import Detection Flags
// ============================================================================

#[derive(Default)]
struct ImportFlags {
    nestjs: bool,
    nestjs_cqrs: bool,
    nestjs_graphql: bool,
    routing_controllers: bool,
    fastify: bool,
    socketio: bool,
    bullmq: bool,
    gcp_pubsub: bool,
    rabbitmq: bool,
    typeorm: bool,
    sequelize: bool,
    trpc: bool,
    nextjs: bool,
    remix: bool,
    pothos: bool,
    graphql_server: bool,
    angular: bool,
    vue: bool,
    svelte: bool,
    react: bool,
    vite: bool,
    vscode: bool,
}

impl ImportFlags {
    fn from_imports(imports: &[String], project_packages: &[String]) -> Self {
        let mut f = Self::default();
        for pkg in imports.iter().chain(project_packages.iter()) {
            let low = pkg.to_ascii_lowercase();
            if low == "fastify" || low.starts_with("fastify/") {
                f.fastify = true;
            }
            if low == "socket.io" || low == "socket.io-client" {
                f.socketio = true;
            }
            if low == "bullmq"
                || low == "bull"
                || low == "@nestjs/bull"
                || low == "@nestjs/bullmq"
            {
                f.bullmq = true;
            }
            if low == "typeorm"
                || low.starts_with("typeorm/")
                || low == "@nestjs/typeorm"
                || low.contains("twenty-orm")
                || low.contains("nestjs-kysely")
            {
                f.typeorm = true;
            }
            if low == "sequelize"
                || low.starts_with("sequelize/")
                || low == "sequelize-typescript"
                || low == "@nestjs/sequelize"
            {
                f.sequelize = true;
            }
        }
        for imp in imports {
            let low = imp.to_ascii_lowercase();
            if low.starts_with("@fastify/") {
                f.fastify = true;
            }
            if low.contains("message-queue")
                || low.contains("queue.decorator")
                || low.contains("queue.service")
                || low.contains("job.repository")
            {
                f.bullmq = true;
            }
            if low.starts_with("@google-cloud")
                || low.contains("pubsub")
                || low.contains("pub-sub")
            {
                f.gcp_pubsub = true;
            }
            if low == "amqplib"
                || low == "amqp-connection-manager"
                || low.contains("rabbit")
            {
                f.rabbitmq = true;
            }
            if low.starts_with("@nestjs/") {
                f.nestjs = true;
                if low.contains("cqrs") {
                    f.nestjs_cqrs = true;
                }
                if low.contains("graphql") {
                    f.nestjs_graphql = true;
                }
                if low.contains("typeorm") {
                    f.typeorm = true;
                }
                if low.contains("sequelize") {
                    f.sequelize = true;
                }
            }
            if low == "routing-controllers" || low.starts_with("routing-controllers/") {
                f.routing_controllers = true;
            }
            if low == "typeorm"
                || low.starts_with("typeorm/")
                || low.contains("twenty-orm")
                || low.contains("nestjs-kysely")
            {
                f.typeorm = true;
            }
            if low == "sequelize"
                || low.starts_with("sequelize/")
                || low == "sequelize-typescript"
            {
                f.sequelize = true;
            }
            if low.starts_with("@trpc/") {
                f.trpc = true;
            }
            if low == "next" || low.starts_with("next/") {
                f.nextjs = true;
            }
            if low.starts_with("@remix-run/")
                || low == "react-router"
                || low == "react-router-dom"
                || low.starts_with("@react-router/")
            {
                f.remix = true;
            }
            if low.starts_with("@pothos/") {
                f.pothos = true;
            }
            if low == "graphql-yoga"
                || low.starts_with("@apollo/server")
                || low.starts_with("apollo-server")
                || low == "type-graphql"
            {
                f.graphql_server = true;
            }
            if low.starts_with("@angular/") {
                f.angular = true;
            }
            if low == "vue" || low.starts_with("vue/") {
                f.vue = true;
            }
            if low == "svelte" || low.starts_with("svelte/") {
                f.svelte = true;
            }
            if low.contains("vite") {
                f.vite = true;
            }
            if low == "react" || low.starts_with("react-dom") {
                f.react = true;
            }
            if low == "vscode" {
                f.vscode = true;
            }
        }
        f
    }
}

// ============================================================================
// 1. Decorator-Driven Frameworks (NestJS, Routing-Controllers, TypeORM, Sequelize, Angular)
// ============================================================================

fn apply_decorators(
    ctx: &ParseContext<'_>,
    project_name: &str,
    file_id: &str,
    flags: &ImportFlags,
    decorators: &[DecoratorSite<'_>],
    pf: &mut ParsedFile,
) {
    // Pre-pass: collect class-level @Controller / @JsonController prefixes and per-class / per-method @Version tags
    // in case core.rs did not attach `class_route_prefix` for @JsonController or object-arg @Controller.
    let mut fallback_controller_prefix: Option<String> = None;
    let mut fallback_class_version: Option<String> = None;
    let mut body_versions: FxHashMap<&str, String> = FxHashMap::default();
    let mut class_versions: FxHashMap<&str, String> = FxHashMap::default();
    let mut is_routing_controllers = flags.routing_controllers;

    let format_ver = |raw: &str| -> Option<String> {
        let clean = raw.trim().trim_matches('/');
        if clean.is_empty() {
            None
        } else if clean.starts_with('v') || clean.starts_with('V') {
            Some(clean.to_owned())
        } else {
            Some(format!("v{clean}"))
        }
    };

    for dec in decorators {
        let name = short_decorator_name(dec.name);
        match name {
            "Controller" | "JsonController" => {
                if name == "JsonController" {
                    is_routing_controllers = true;
                }
                if let Some(p) = extract_route_arg(dec) {
                    fallback_controller_prefix = Some(p);
                }
                if let Some(v) = extract_object_prop_from_args(dec, "version")
                    && let Some(formatted) = format_ver(&v)
                {
                    if !dec.target_id.is_empty() {
                        class_versions
                            .entry(dec.target_id.as_str())
                            .or_insert_with(|| formatted.clone());
                    }
                    if fallback_class_version.is_none() {
                        fallback_class_version = Some(formatted);
                    }
                }
            }
            "Version" => {
                if let Some(v) = extract_first_string_or_array_item(dec)
                    && let Some(formatted) = format_ver(&v)
                {
                    if dec.is_type_level {
                        if !dec.target_id.is_empty() {
                            class_versions
                                .entry(dec.target_id.as_str())
                                .or_insert_with(|| formatted.clone());
                        }
                        if fallback_class_version.is_none() {
                            fallback_class_version = Some(formatted);
                        }
                    } else if !dec.owner_id.is_empty() {
                        // Mirrors C# `NestJsLibraryParser.GetVersionForNode`: in Tree-sitter TS,
                        // `decorator` and `method_definition` are sibling children of `class_body`,
                        // so the first `@Version(...)` inside the class body applies to the class.
                        body_versions
                            .entry(dec.owner_id.as_str())
                            .or_insert(formatted);
                    }
                }
            }
            _ => {}
        }
    }

    let route_framework = if is_routing_controllers && !flags.nestjs {
        "routing-controllers"
    } else {
        "nestjs"
    };

    for dec in decorators {
        let name = short_decorator_name(dec.name);
        match name {
            // --- HTTP Route Decorators (NestJS & routing-controllers) ---
            "Get" | "Post" | "Put" | "Delete" | "Patch" | "All" | "Head" | "Options" => {
                let http_method = name.to_ascii_uppercase();
                let method_route = extract_route_arg(dec).unwrap_or_default();
                let class_prefix = if !dec.class_route_prefix.is_empty() {
                    dec.class_route_prefix.as_str()
                } else {
                    fallback_controller_prefix.as_deref().unwrap_or("")
                };
                let mut route = normalize_http_route(class_prefix, &method_route);
                let active_version = body_versions
                    .get(dec.owner_id.as_str())
                    .or_else(|| class_versions.get(dec.owner_id.as_str()))
                    .or(fallback_class_version.as_ref());
                if let Some(ver) = active_version {
                    route = normalize_http_route(ver, &route);
                }
                let ep_id = ids::endpoint_id(project_name, &http_method, &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{http_method}:{route}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("http_method", json!(http_method))
                        .with_prop("route", json!(route))
                        .with_prop("framework", json!(route_framework))
                        .with_prop("handler", json!(dec.target_name))
                        .with_prop("line", json!(dec.line))
                        .with_prop("start_line", json!(dec.line)),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if !dec.target_id.is_empty() {
                    pf.add_edge(ExtractedEdge::new(
                        &dec.target_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                    pf.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &dec.target_id,
                        RelationshipKind::Triggers,
                    ));
                }
            }

            // --- NestJS WebSocket Gateway ---
            "SubscribeMessage" => {
                let event = extract_first_string(dec).unwrap_or_else(|| dec.target_name.clone());
                let route = event.trim_start_matches('/').to_owned();
                let ep_id = ids::endpoint_id(project_name, "WS", &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("WS:{route}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("http_method", json!("WS"))
                        .with_prop("protocol", json!("WS"))
                        .with_prop("route", json!(route))
                        .with_prop("framework", json!("nestjs"))
                        .with_prop("handler", json!(dec.target_name))
                        .with_prop("line", json!(dec.line)),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if !dec.target_id.is_empty() {
                    pf.add_edge(ExtractedEdge::new(
                        &dec.target_id,
                        &ep_id,
                        RelationshipKind::Exposes,
                    ));
                    pf.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &dec.target_id,
                        RelationshipKind::Triggers,
                    ));
                }
            }

            // --- NestJS / TypeGraphQL Resolvers ---
            "Query" | "Mutation" | "Subscription"
                if flags.nestjs_graphql || flags.graphql_server =>
            {
                let op = name.to_ascii_uppercase();
                let field_name = extract_object_prop_from_args(dec, "name")
                    .or_else(|| extract_first_string(dec))
                    .unwrap_or_else(|| dec.target_name.clone());
                let route = format!("/{}", field_name.trim_start_matches('/'));
                let ep_id = ids::endpoint_id(project_name, &op, &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{op} {route}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("http_method", json!(op))
                        .with_prop("protocol", json!("GraphQL"))
                        .with_prop("graphql_field", json!(field_name))
                        .with_prop("route", json!(route))
                        .with_prop("framework", json!("nestjs-graphql"))
                        .with_prop("handler", json!(dec.target_name))
                        .with_prop("line", json!(dec.line)),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if !dec.target_id.is_empty() {
                    pf.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &dec.target_id,
                        RelationshipKind::Triggers,
                    ));
                }
            }

            // --- NestJS gRPC ---
            "GrpcMethod" | "GrpcStreamMethod" => {
                let svc = dec
                    .args
                    .first()
                    .and_then(|a| a.string_value.as_deref())
                    .unwrap_or("");
                let rpc = dec
                    .args
                    .get(1)
                    .and_then(|a| a.string_value.as_deref())
                    .unwrap_or(dec.target_name.as_str());
                let route = if !svc.is_empty() {
                    format!("/{svc}/{rpc}")
                } else {
                    format!("/{rpc}")
                };
                let ep_id = ids::endpoint_id(project_name, "RPC", &route);
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("RPC {route}"))
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("http_method", json!("RPC"))
                        .with_prop("protocol", json!("gRPC"))
                        .with_prop("route", json!(route))
                        .with_prop("framework", json!("nestjs"))
                        .with_prop("line", json!(dec.line)),
                );
                pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
                if !dec.target_id.is_empty() {
                    pf.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &dec.target_id,
                        RelationshipKind::Triggers,
                    ));
                }
            }

            // --- NestJS Microservices / Queues / EventEmitter ---
            "EventPattern" | "MessagePattern" | "RabbitSubscribe" | "Process" | "OnEvent" => {
                let (broker, topic_name) = match name {
                    "RabbitSubscribe" => {
                        let topic = extract_object_prop_from_args(dec, "queue")
                            .or_else(|| extract_object_prop_from_args(dec, "routingKey"))
                            .or_else(|| extract_object_prop_from_args(dec, "exchange"))
                            .or_else(|| extract_first_string(dec))
                            .unwrap_or_else(|| dec.target_name.clone());
                        ("rabbitmq", topic)
                    }
                    "Process" => {
                        let topic = extract_first_string(dec)
                            .or_else(|| extract_object_prop_from_args(dec, "name"))
                            .unwrap_or_else(|| dec.target_name.clone());
                        ("bull", topic)
                    }
                    "OnEvent" => {
                        let topic = extract_first_string(dec)
                            .unwrap_or_else(|| dec.target_name.clone());
                        ("eventemitter", topic)
                    }
                    _ => {
                        let topic = extract_first_string(dec)
                            .or_else(|| extract_object_prop_from_args(dec, "cmd"))
                            .or_else(|| extract_object_prop_from_args(dec, "pattern"))
                            .unwrap_or_else(|| dec.target_name.clone());
                        ("nestjs", topic)
                    }
                };
                let tid = ids::topic_id(broker, &topic_name);
                pf.add_node(
                    ExtractedNode::new(&tid, NodeKind::Topic, &topic_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("broker", json!(broker))
                        .with_prop("decorator", json!(name))
                        .with_prop("line", json!(dec.line)),
                );
                let consumer_id = if dec.target_id.is_empty() {
                    file_id
                } else {
                    dec.target_id.as_str()
                };
                pf.add_edge(ExtractedEdge::new(
                    consumer_id,
                    &tid,
                    RelationshipKind::Consumes,
                ));
                pf.add_edge(ExtractedEdge::new(
                    &tid,
                    consumer_id,
                    RelationshipKind::Triggers,
                ));
            }

            // --- NestJS Schedulers (@Cron, @Interval, @Timeout) ---
            "Cron" | "Interval" | "Timeout" => {
                let kind_slug = name.to_ascii_lowercase();
                let schedule = extract_first_string(dec)
                    .or_else(|| dec.args.first().map(|a| a.raw.trim().to_owned()))
                    .unwrap_or_default();
                let entry_name = if dec.target_name.is_empty() {
                    format!("{name}:{}", dec.line)
                } else {
                    dec.target_name.clone()
                };
                let eid = ids::entrypoint_id(project_name, &format!("nestjs_{kind_slug}"), &entry_name);
                pf.add_node(
                    ExtractedNode::new(&eid, NodeKind::EntryPoint, &entry_name)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_prop("entrypoint_kind", json!(format!("nestjs_{kind_slug}")))
                        .with_prop("is_scheduler_job", json!(true))
                        .with_prop("framework", json!("nestjs"))
                        .with_prop("schedule", json!(schedule))
                        .with_prop("line", json!(dec.line))
                        .with_prop("start_line", json!(dec.line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    file_id,
                    &eid,
                    RelationshipKind::HasEntrypoint,
                ));
                if !dec.target_id.is_empty() {
                    pf.add_edge(ExtractedEdge::new(
                        &dec.target_id,
                        &eid,
                        RelationshipKind::Consumes,
                    ));
                    pf.add_edge(ExtractedEdge::new(
                        &eid,
                        &dec.target_id,
                        RelationshipKind::Triggers,
                    ));
                }
            }

            // --- NestJS CQRS Handlers ---
            "CommandHandler" | "QueryHandler" | "EventsHandler" | "EventHandler" => {
                let (msg_kind, handle_rel) = match name {
                    "CommandHandler" => ("command", RelationshipKind::HandlesCommand),
                    "QueryHandler" => ("query", RelationshipKind::HandlesQuery),
                    _ => ("event", RelationshipKind::HandlesEvent),
                };
                let handler_id = if dec.target_id.is_empty() {
                    file_id
                } else {
                    dec.target_id.as_str()
                };
                // Support multiple event types in @EventsHandler(EventA, EventB)
                for arg in &dec.args {
                    let msg_name = clean_identifier(arg.raw);
                    if msg_name.is_empty() {
                        continue;
                    }
                    let mid = ids::message_id(msg_kind, msg_name);
                    pf.add_node(
                        ExtractedNode::new(&mid, NodeKind::Message, msg_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_prop("message_kind", json!(msg_kind))
                            .with_prop("framework", json!("nestjs-cqrs"))
                            .with_prop("line", json!(dec.line)),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        handler_id,
                        &mid,
                        RelationshipKind::Consumes,
                    ));
                    pf.add_edge(ExtractedEdge::new(handler_id, &mid, handle_rel));
                    pf.add_unresolved(
                        UnresolvedRef::new(handler_id, msg_name, RelationshipKind::UsesType)
                            .with_line(dec.line),
                    );
                }
            }

            // --- TypeORM @Entity / @ViewEntity ---
            "Entity" | "ViewEntity" => {
                let table_name = extract_first_string(dec)
                    .or_else(|| extract_object_prop_from_args(dec, "name"))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| dec.target_name.clone());
                if !table_name.is_empty() {
                    let schema = extract_object_prop_from_args(dec, "schema");
                    emit_orm_table_mapping(
                        pf,
                        ctx.file_path,
                        &dec.target_id,
                        file_id,
                        &table_name,
                        &dec.target_name,
                        "typeorm",
                        schema.as_deref(),
                        dec.line,
                    );
                }
            }

            // --- Sequelize @Table({ tableName: '...' }) ---
            "Table" => {
                let table_name = extract_first_string(dec)
                    .or_else(|| extract_object_prop_from_args(dec, "tableName"))
                    .or_else(|| extract_object_prop_from_args(dec, "name"))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| dec.target_name.clone());
                if !table_name.is_empty() {
                    let schema = extract_object_prop_from_args(dec, "schema");
                    let orm = if flags.typeorm && !flags.sequelize {
                        "typeorm"
                    } else {
                        "sequelize"
                    };
                    emit_orm_table_mapping(
                        pf,
                        ctx.file_path,
                        &dec.target_id,
                        file_id,
                        &table_name,
                        &dec.target_name,
                        orm,
                        schema.as_deref(),
                        dec.line,
                    );
                }
            }

            // --- NestJS @Module / Angular @Component / @Injectable / @NgModule / @Directive / @Pipe ---
            "Module" | "Component" | "Injectable" | "NgModule" | "Directive" | "Pipe" => {
                if matches!(name, "Module" | "NgModule" | "Component")
                    && let Some(arg) = dec.args.first()
                {
                    let owner_id = if dec.target_id.is_empty() {
                        file_id
                    } else {
                        dec.target_id.as_str()
                    };
                    for (target_type, rel_kind) in extract_module_decorator_refs(arg.raw) {
                        pf.add_unresolved(
                            UnresolvedRef::new(owner_id, target_type, rel_kind).with_line(dec.line),
                        );
                    }
                }
                if (flags.angular || !dec.target_id.is_empty()) && name != "Module" {
                    let selector = extract_object_prop_from_args(dec, "selector");
                    let framework = if flags.angular {
                        "angular"
                    } else if flags.nestjs && name == "Injectable" {
                        "nestjs"
                    } else {
                        "angular"
                    };
                    if let Some(node) = pf.nodes.iter_mut().find(|n| n.id == dec.target_id) {
                        node.set_prop("framework", json!(framework));
                        node.set_prop("decorator_role", json!(name));
                        if let Some(sel) = selector {
                            node.set_prop("selector", json!(sel));
                        }
                    }
                }
            }

            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_orm_table_mapping(
    pf: &mut ParsedFile,
    file_path: &str,
    target_id: &str,
    file_id: &str,
    table_name: &str,
    entity_name: &str,
    orm: &str,
    schema: Option<&str>,
    line: u32,
) {
    let tid = ids::table_id(table_name);
    let mut tnode = ExtractedNode::new(&tid, NodeKind::Table, table_name)
        .with_path(file_path)
        .with_file_path(file_path)
        .with_prop("orm", json!(orm))
        .with_prop("line", json!(line))
        .with_prop("start_line", json!(line));
    if !entity_name.is_empty() {
        tnode = tnode.with_prop("entity", json!(entity_name));
    }
    if let Some(s) = schema {
        tnode = tnode.with_prop("schema", json!(s));
    }
    pf.add_node(tnode);

    let src = if target_id.is_empty() {
        file_id
    } else {
        target_id
    };
    pf.add_edge(ExtractedEdge::new(src, &tid, RelationshipKind::PersistedIn));
    pf.add_edge(ExtractedEdge::new(
        src,
        &tid,
        RelationshipKind::AccessesTable,
    ));
}

const EXTERNAL_NEST_MODULES: &[&str] = &[
    "TypeOrmModule", "ConfigModule", "BullModule", "ScheduleModule", "CacheModule",
    "HttpModule", "EventEmitterModule", "GraphQLModule", "ServeStaticModule",
    "MulterModule", "PassportModule", "JwtModule", "ClientsModule", "TerminusModule",
    "ClsModule", "DiscoveryModule", "RouterModule", "DevtoolsModule", "CommonModule",
    "APP_GUARD", "APP_INTERCEPTOR", "APP_FILTER", "APP_PIPE", "forwardRef",
];

fn extract_module_decorator_refs(raw_obj: &str) -> Vec<(String, RelationshipKind)> {
    let trimmed = raw_obj.trim();
    if !trimmed.starts_with('{') {
        return Vec::new();
    }
    let inner = &trimmed[1..trimmed.len().saturating_sub(1)];
    let bytes = inner.as_bytes();
    let mut out: Vec<(String, RelationshipKind)> = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',' || bytes[i] == b'\'' || bytes[i] == b'"') {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
            i += 1;
        }
        let key = &inner[key_start..i];
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'\'' || bytes[i] == b'"') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b':' {
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            continue;
        }
        i += 1; // skip ':'
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val_start = i;
        let mut depth = 0i32;
        let mut in_str: Option<u8> = None;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = in_str {
                if b == b'\\' {
                    i += 2;
                    continue;
                }
                if b == q {
                    in_str = None;
                }
            } else {
                match b {
                    b'\'' | b'"' | b'`' => in_str = Some(b),
                    b'[' | b'{' | b'(' => depth += 1,
                    b']' | b'}' | b')' => depth -= 1,
                    b',' if depth <= 0 => break,
                    _ => {}
                }
            }
            i += 1;
        }
        let val_slice = &inner[val_start..i];
        let rel_opt = match key {
            "imports" | "declarations" | "bootstrap" => Some(RelationshipKind::DependsOn),
            "providers" | "controllers" | "exports" => Some(RelationshipKind::UsesType),
            _ => None,
        };
        if let Some(rel) = rel_opt {
            collect_pascal_identifiers_in_module_array(val_slice, rel, &mut out);
        }
    }
    out
}

fn collect_pascal_identifiers_in_module_array(
    slice: &str,
    rel: RelationshipKind,
    out: &mut Vec<(String, RelationshipKind)>,
) {
    let bytes = slice.as_bytes();
    let mut i = 0usize;
    let mut in_str: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        if matches!(b, b'\'' | b'"' | b'`') {
            in_str = Some(b);
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
            let prev_dot = i > 0 && bytes[i - 1] == b'.';
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$') {
                i += 1;
            }
            let ident = &slice[start..i];
            if !prev_dot
                && ident.as_bytes()[0].is_ascii_uppercase()
                && !EXTERNAL_NEST_MODULES.contains(&ident)
                && !out.iter().any(|(n, k)| n == ident && *k == rel)
            {
                out.push((ident.to_owned(), rel));
            }
            continue;
        }
        i += 1;
    }
}

// ============================================================================
// 2. Call-Site Framework Patterns
// ============================================================================

