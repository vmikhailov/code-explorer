use super::*;
use crate::{DecoratorAction, DecoratorRule};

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
                receiver_hints: &["fastify", "app", "server", "instance"],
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
                receiver_hints: &["hono", "app", "router"],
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
                receiver_hints: &["koarouter", "router", "app"],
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
                receiver_hints: &["elysia", "router", "route"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "ai-sdk-ts",
            name: "AI SDK / OpenAI / Anthropic / Gemini (TypeScript)",
            supported_patterns: &[
                "openai",
                "openai/*",
                "@anthropic-ai/sdk*",
                "@google/generative-ai*",
                "@google/genai*",
                "ai",
                "@ai-sdk/*",
            ],
            is_built_in: false,
            outbound_http_rules: &[OutboundHttpRule {
                methods: &[
                    "create",
                    "generateText",
                    "streamText",
                    "generateObject",
                    "streamObject",
                    "embed",
                    "generateContent",
                ],
                receiver_hints: &[
                    "openai",
                    "completions",
                    "embeddings",
                    "messages",
                    "anthropic",
                    "model",
                ],
                url_arg_index: 0,
                service_label: "ai-llm-api",
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "nestjs-cqrs",
            name: "NestJS CQRS",
            supported_patterns: &["@nestjs/cqrs", "@nestjs/cqrs/*"],
            is_built_in: false,
            messaging_rules: &[MessagingRule {
                broker: "cqrs-bus",
                publish_methods: &["execute", "publish", "publishAll"],
                subscribe_methods: &[],
                receiver_hints: &["commandBus", "queryBus", "eventBus"],
                topic_arg_index: 0,
                static_topic: None,
            }],
            decorator_rules: &[
                DecoratorRule {
                    names: &["CommandHandler", "QueryHandler", "EventsHandler", "Saga"],
                    is_type_level: true,
                    action: DecoratorAction::MessagingTopic {
                        broker: "cqrs-bus",
                        arg_names: &[],
                        default_topic: "cqrs-message",
                        is_publish: false,
                        emit_entrypoint: true,
                    },
                    require_import: true,
                },
            ],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "trpc",
            name: "tRPC",
            supported_patterns: &["@trpc/server*", "@trpc/client*", "@trpc/next*", "@trpc/react-query*"],
            is_built_in: false,
            http_route_rules: &[HttpRouteRule {
                methods: &["query", "mutation", "subscription"],
                receiver_hints: &["procedure", "publicProcedure", "protectedProcedure"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "pothos-graphql",
            name: "Pothos GraphQL",
            supported_patterns: &["@pothos/core*", "@pothos/*"],
            is_built_in: false,
            http_route_rules: &[HttpRouteRule {
                methods: &["queryField", "mutationField", "subscriptionField", "queryFields", "mutationFields"],
                receiver_hints: &["builder"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "temporal-ts",
            name: "Temporal Workflows (TypeScript)",
            supported_patterns: &["@temporalio/workflow*", "@temporalio/client*", "@temporalio/worker*", "@temporalio/activity*"],
            is_built_in: false,
            messaging_rules: &[MessagingRule {
                broker: "temporal",
                publish_methods: &["start", "execute", "signal", "signalWithStart", "executeChild", "startChild"],
                subscribe_methods: &["setHandler"],
                receiver_hints: &["workflow", "client"],
                topic_arg_index: 0,
                static_topic: Some("temporal-workflow"),
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "angular-core",
            name: "Angular Core & Router",
            supported_patterns: &["@angular/core", "@angular/core/*", "@angular/router", "@angular/router/*"],
            is_built_in: false,
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "remix-react-router",
            name: "Remix & React Router",
            supported_patterns: &["@remix-run/*", "react-router", "react-router-dom", "react-router/*"],
            is_built_in: false,
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "effect-ts",
            name: "Effect-TS",
            supported_patterns: &["effect", "effect/*", "@effect/*"],
            is_built_in: false,
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "vscode-ext",
            name: "VS Code Extension API",
            supported_patterns: &["vscode", "@types/vscode"],
            is_built_in: false,
            http_route_rules: &[HttpRouteRule {
                methods: &["registerCommand", "registerTextEditorCommand", "registerWebviewViewProvider", "registerTreeDataProvider"],
                receiver_hints: &["commands", "window"],
                route_arg_index: 0,
            }],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "js-test-build",
            name: "JS/TS Test & Build Frameworks (Jest / Vitest / Mocha / Playwright / Cypress / Vite)",
            supported_patterns: &[
                "jest",
                "@types/jest",
                "vitest",
                "mocha",
                "@types/mocha",
                "cypress",
                "@playwright/test*",
                "playwright*",
                "@testing-library/react*",
                "@testing-library/vue*",
                "vite",
            ],
            is_built_in: false,
            ..DeclarativeExtension::EMPTY
        },
    ]
}
