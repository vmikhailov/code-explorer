    use super::*;
    use ce_parsers_shared::{CallArg, parse_tree};

    fn parse_ts(src: &str) -> Tree {
        let lang: tree_sitter::Language = tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into();
        parse_tree(&lang, src, "typescript").expect("parse ts")
    }

    #[test]
    fn nestjs_controller_cqrs_bootstrap_and_messaging() {
        let src = r#"
import { Controller, Get, Post } from '@nestjs/common';
import { NestFactory } from '@nestjs/core';
import { CommandHandler } from '@nestjs/cqrs';
import { EventPattern } from '@nestjs/microservices';
import { Cron } from '@nestjs/schedule';
"#;
        let tree = parse_ts(src);
        let ctx = ParseContext::new("src/orders.controller.ts", src)
            .with_project("ws:p:api:", "api");
        let imports = vec![
            "@nestjs/common".to_owned(),
            "@nestjs/core".to_owned(),
            "@nestjs/cqrs".to_owned(),
            "@nestjs/microservices".to_owned(),
            "@nestjs/schedule".to_owned(),
        ];
        let decorators = vec![
            DecoratorSite {
                name: "Get",
                args: vec![CallArg {
                    raw: "':id'",
                    string_value: Some(":id".to_owned()),
                    is_numeric: false,
                }],
                line: 10,
                target_id: "ws:sym:src/orders.controller.ts:Function:getOrder:11".to_owned(),
                target_name: "getOrder".to_owned(),
                class_route_prefix: "orders".to_owned(),
                ..Default::default()
            },
            DecoratorSite {
                name: "EventPattern",
                args: vec![CallArg {
                    raw: "'order.created'",
                    string_value: Some("order.created".to_owned()),
                    is_numeric: false,
                }],
                line: 15,
                target_id: "ws:sym:src/orders.controller.ts:Function:onOrderCreated:16".to_owned(),
                target_name: "onOrderCreated".to_owned(),
                class_route_prefix: String::new(),
                ..Default::default()
            },
            DecoratorSite {
                name: "Cron",
                args: vec![CallArg {
                    raw: "'0 * * * *'",
                    string_value: Some("0 * * * *".to_owned()),
                    is_numeric: false,
                }],
                line: 20,
                target_id: "ws:sym:src/orders.controller.ts:Function:syncOrders:21".to_owned(),
                target_name: "syncOrders".to_owned(),
                class_route_prefix: String::new(),
                ..Default::default()
            },
            DecoratorSite {
                name: "CommandHandler",
                args: vec![CallArg {
                    raw: "CreateOrderCommand",
                    string_value: None,
                    is_numeric: false,
                }],
                line: 25,
                target_id: "ws:sym:src/orders.controller.ts:Type:CreateOrderHandler".to_owned(),
                target_name: "CreateOrderHandler".to_owned(),
                class_route_prefix: String::new(),
                ..Default::default()
            },
        ];
        let calls = vec![CallSite {
            receiver: "NestFactory",
            method: "create",
            full_callee: "NestFactory.create",
            args: vec![CallArg {
                raw: "AppModule",
                string_value: None,
                is_numeric: false,
            }],
            line: 30,
            col: 5,
            enclosing_id: "ws:sym:src/orders.controller.ts:Function:bootstrap:29".to_owned(),
        }];

        let mut pf = ParsedFile::new(ctx.file_path, "typescript");
        apply_ts_frameworks(&tree, src, &ctx, &imports, &calls, &decorators, false, &mut pf);

        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/orders/:id"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "order.created"));
        assert!(pf.nodes.iter().any(|n| {
            n.kind == NodeKind::EntryPoint
                && n.prop("entrypoint_kind") == Some(&json!("nestjs_cron"))
        }));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Message && n.name == "CreateOrderCommand"));
        assert!(pf.nodes.iter().any(|n| {
            n.kind == NodeKind::EntryPoint
                && n.prop("entrypoint_kind") == Some(&json!("nestjs_bootstrap"))
        }));
    }

    #[test]
    fn cloudflare_worker_handlers_and_service_bindings() {
        let src = r#"
export default {
  async fetch(request: Request, env: Env) {
    return env.AUTH_SERVICE.fetch("https://auth.internal/verify");
  },
  async queue(batch: MessageBatch, env: Env) {},
  async scheduled(event: ScheduledEvent, env: Env) {},
};
"#;
        let tree = parse_ts(src);
        let ctx = ParseContext::new("src/index.ts", src).with_project("ws:p:worker:", "worker");
        let calls = vec![CallSite {
            receiver: "env.AUTH_SERVICE",
            method: "fetch",
            full_callee: "env.AUTH_SERVICE.fetch",
            args: vec![CallArg {
                raw: "\"https://auth.internal/verify\"",
                string_value: Some("https://auth.internal/verify".to_owned()),
                is_numeric: false,
            }],
            line: 4,
            col: 12,
            enclosing_id: "ws:sym:src/index.ts:Function:fetch:3".to_owned(),
        }];

        let mut pf = ParsedFile::new(ctx.file_path, "typescript");
        apply_ts_frameworks(&tree, src, &ctx, &[], &calls, &[], false, &mut pf);

        for kind in ["cf_worker_fetch", "cf_worker_queue", "cf_worker_scheduled"] {
            assert!(
                pf.nodes.iter().any(|n| {
                    n.kind == NodeKind::EntryPoint && n.prop("entrypoint_kind") == Some(&json!(kind))
                }),
                "missing EntryPoint {kind}"
            );
        }
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "AUTH_SERVICE"));
        assert!(pf
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::ServiceCall));
    }

    #[test]
    fn typeorm_and_sequelize_tables_and_queries() {
        let src = "";
        let tree = parse_ts(src);
        let ctx = ParseContext::new("src/user.entity.ts", src).with_project("ws:p:db:", "db");
        let imports = vec!["typeorm".to_owned(), "sequelize-typescript".to_owned()];
        let decorators = vec![
            DecoratorSite {
                name: "Entity",
                args: vec![CallArg {
                    raw: "'users'",
                    string_value: Some("users".to_owned()),
                    is_numeric: false,
                }],
                line: 3,
                target_id: "ws:sym:src/user.entity.ts:Type:User".to_owned(),
                target_name: "User".to_owned(),
                class_route_prefix: String::new(),
                ..Default::default()
            },
            DecoratorSite {
                name: "Table",
                args: vec![CallArg {
                    raw: "{ tableName: 'audit_logs' }",
                    string_value: None,
                    is_numeric: false,
                }],
                line: 12,
                target_id: "ws:sym:src/user.entity.ts:Type:AuditLog".to_owned(),
                target_name: "AuditLog".to_owned(),
                class_route_prefix: String::new(),
                ..Default::default()
            },
        ];
        let calls = vec![
            CallSite {
                receiver: "this.userRepository",
                method: "createQueryBuilder",
                full_callee: "this.userRepository.createQueryBuilder",
                args: vec![CallArg {
                    raw: "'user'",
                    string_value: Some("user".to_owned()),
                    is_numeric: false,
                }],
                line: 20,
                col: 5,
                enclosing_id: "ws:sym:src/user.entity.ts:Function:findActive:19".to_owned(),
            },
            CallSite {
                receiver: "sequelize",
                method: "define",
                full_callee: "sequelize.define",
                args: vec![CallArg {
                    raw: "'sessions'",
                    string_value: Some("sessions".to_owned()),
                    is_numeric: false,
                }],
                line: 25,
                col: 5,
                enclosing_id: ctx.file_id(),
            },
        ];

        let mut pf = ParsedFile::new(ctx.file_path, "typescript");
        apply_ts_frameworks(&tree, src, &ctx, &imports, &calls, &decorators, false, &mut pf);

        for tbl in ["users", "audit_logs", "sessions"] {
            assert!(
                pf.nodes
                    .iter()
                    .any(|n| n.kind == NodeKind::Table && n.name == tbl),
                "missing Table {tbl}"
            );
        }
        assert!(pf
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::AccessesTable));
    }

    #[test]
    fn graphql_parser_extracts_sdl_and_operations() {
        let src = r#"
# Schema definitions
interface Node {
  id: ID!
}

enum Role {
  ADMIN
  USER
}

type User implements Node {
  id: ID!
  email: String!
  role: Role!
}

input CreateUserInput {
  email: String!
}

type Query {
  user(id: ID!): User
  users: [User!]!
}

type Mutation {
  createUser(input: CreateUserInput!): User!
}

query GetUserProfile($id: ID!) {
  profile: user(id: $id) {
    id
    email
  }
}
"#;
        let ctx = ParseContext::new("schema/users.graphql", src)
            .with_project("ws:p:api:", "api");
        let pf = GraphQLParser::new().parse(&ctx).expect("parse graphql");

        for tname in ["Node", "Role", "User", "CreateUserInput", "Query", "Mutation"] {
            assert!(
                pf.nodes
                    .iter()
                    .any(|n| n.kind == NodeKind::Type && n.name == tname),
                "missing GraphQL Type {tname}"
            );
        }
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "QUERY /user"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "QUERY /users"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "MUTATION /createUser"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "GetUserProfile"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name == "user"));
        assert!(pf
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::Implements && r.target_name == "Node"));
    }

    #[test]
    fn generic_await_http_calls_and_router_mounts() {
        let src = r#"
import calculationRoute from './src/route/calculation.route';
export class SourcesService {
  async validateAdFormats() {
    const { data: adFormats } = await httpUtil.get<IExternalPostbackAdFormat[]>(`${this.apiHosts.adHub}/api/v1/ad-formats`, 'ping service: ad-hub');
    let response = await this.apiClientService.post<{ status: string; data: any }>('BUNDLE_STATS_V2', { bundle_ids: [] });
  }
}
app.use('/api', calculationRoute);
"#;
        let _tree = parse_ts(src);
        let ctx = ParseContext::new("sources/src/sources.service.ts", src)
            .with_project("ws:p:sources:", "sources");
        let pf = crate::typescript::TypeScriptParser::new()
            .parse(&ctx)
            .expect("parse ts");
        assert!(
            pf.nodes
                .iter()
                .any(|n| n.kind == NodeKind::ExternalService && n.name == "http-route:/api/v1/ad-formats"),
            "missing generic await httpUtil.get<T> external service"
        );
        assert!(
            pf.nodes
                .iter()
                .any(|n| n.kind == NodeKind::ExternalService && n.name == "http-symbol:BUNDLE_STATS_V2"),
            "missing generic await apiClientService.post<T>('BUNDLE_STATS_V2') external service"
        );
    }
