use super::*;

pub(super) fn specs() -> Vec<DeclarativeExtension> {
    vec![
        // =====================================================================
        // 6. HTTP Server Route Rules
        // =====================================================================
        DeclarativeExtension {
            id: "express",
            name: "Express",
            supported_patterns: &["express", "@types/express"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[HttpRouteRule {
                methods: &["get", "post", "put", "delete", "patch", "options", "head", "all"],
                receiver_hints: &["app", "router", "express"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "fastify",
            name: "Fastify",
            supported_patterns: &["fastify"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[HttpRouteRule {
                methods: &["get", "post", "put", "delete", "patch", "options", "head", "all"],
                receiver_hints: &["fastify"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "hono",
            name: "Hono",
            supported_patterns: &["hono", "hono/*", "@hono/*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[HttpRouteRule {
                methods: &["get", "post", "put", "delete", "patch", "options", "head", "all"],
                receiver_hints: &["hono"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "koa",
            name: "Koa",
            supported_patterns: &["@koa/router", "koa-router", "koa"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[HttpRouteRule {
                methods: &[
                    "get", "post", "put", "delete", "del", "patch", "options", "head", "all",
                ],
                receiver_hints: &["koarouter"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "elysia-h3-nitro-adonis",
            name: "Elysia, H3/Nitro & AdonisJS",
            supported_patterns: &[
                "elysia*",
                "@elysiajs/*",
                "h3*",
                "nitropack*",
                "@adonisjs/*",
                "@feathersjs/*",
                "@loopback/*",
                "@tsed/*",
                "tsoa*",
                "@ts-rest/*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[HttpRouteRule {
                methods: &["get", "post", "put", "delete", "patch", "options", "head", "all"],
                receiver_hints: &["elysia"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
    ]
}
