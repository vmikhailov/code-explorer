    use super::*;
    use serde_json::Value;

    const SAMPLE_TS: &str = r#"
import { Injectable } from '@nestjs/common';
import type { UserDto } from './dto';

export enum Role {
    Admin = 'ADMIN',
    User = 'USER',
}

export interface IUserRepository {
    findById(id: string): Promise<UserDto | null>;
}

export const DEFAULT_PAGE_SIZE = 25;

export class UserService extends BaseService implements IUserRepository {
    public async findById(id: string): Promise<UserDto | null> {
        if (!id || id.length === 0) {
            return null;
        }
        return await this.repo.fetchUser(id);
    }
}

export async function syncUsers(limit: number, force: boolean): Promise<void> {
    if (force && limit > 0) {
        await runBatch(limit);
    }
}
"#;

    const SAMPLE_TSX: &str = r#"
import React from 'react';
import { Badge } from './Badge';

export const UserCard = ({ name, active }: { name: string; active: boolean }) => {
    return (
        <div className="card">
            <h2>{name}</h2>
            {active ? <Badge label="Active" /> : null}
        </div>
    );
};

export function EmptyState() {
    return <p>No items found</p>;
}
"#;

    const SAMPLE_JS: &str = r#"
const express = require('express');
const app = express();

function listOrders(req, res) {
    return res.json(loadOrders());
}

app.get('/api/orders', listOrders);
app.post('/api/orders', (req, res) => {
    saveOrder(req.body);
    res.status(201).end();
});
"#;

    #[test]
    fn extracts_typescript_classes_interfaces_enums_functions_and_metrics() {
        let parser = TypeScriptParser::new();
        let ctx = ParseContext::new("src/user.service.ts", SAMPLE_TS)
            .with_project("ws:p:api:", "Api");
        let parsed = parser.parse(&ctx).expect("parse TS");

        assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::File));
        assert!(parsed.nodes.iter().any(|n| {
            n.kind == NodeKind::Type
                && n.name == "Role"
                && n.prop("type_kind") == Some(&Value::from("enum"))
        }));
        assert!(parsed.nodes.iter().any(|n| {
            n.kind == NodeKind::Type
                && n.name == "IUserRepository"
                && n.prop("type_kind") == Some(&Value::from("interface"))
        }));
        assert!(parsed.nodes.iter().any(|n| {
            n.kind == NodeKind::Type
                && n.name == "UserService"
                && n.prop("is_exported") == Some(&Value::Bool(true))
        }));
        assert!(parsed.nodes.iter().any(|n| {
            n.kind == NodeKind::Member
                && n.name == "DEFAULT_PAGE_SIZE"
                && n.prop("is_exported") == Some(&Value::Bool(true))
        }));

        let find_fn = parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "findById" && n.prop("symbol") == Some(&Value::from("UserService.findById")))
            .expect("findById method");
        assert_eq!(find_fn.prop("is_async"), Some(&Value::Bool(true)));
        assert_eq!(find_fn.prop("parameter_count"), Some(&Value::from(1)));
        assert!(
            find_fn
                .prop("cyclomatic_complexity")
                .and_then(|v| v.as_u64())
                .unwrap_or(0)
                >= 3
        );

        let sync_fn = parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "syncUsers")
            .expect("syncUsers function");
        assert_eq!(sync_fn.prop("is_async"), Some(&Value::Bool(true)));
        assert_eq!(sync_fn.prop("is_exported"), Some(&Value::Bool(true)));
        assert_eq!(sync_fn.prop("parameter_count"), Some(&Value::from(2)));

        // Imports, inheritance, implements, calls
        assert!(parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "@nestjs/common"));
        assert!(parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "BaseService"));
        assert!(parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::Implements && r.target_name == "IUserRepository"));
        assert!(parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "fetchUser"));
        assert!(parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "runBatch"));
    }

    #[test]
    fn extracts_react_tsx_components() {
        let parser = TypeScriptParser::new();
        let ctx = ParseContext::new("src/UserCard.tsx", SAMPLE_TSX);
        let parsed = parser.parse(&ctx).expect("parse TSX");

        let card = parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "UserCard")
            .expect("UserCard component");
        assert_eq!(card.prop("is_component"), Some(&Value::Bool(true)));
        assert_eq!(card.prop("is_exported"), Some(&Value::Bool(true)));

        let empty = parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "EmptyState")
            .expect("EmptyState component");
        assert_eq!(empty.prop("is_component"), Some(&Value::Bool(true)));
    }

    #[test]
    fn extracts_javascript_express_routes_and_commonjs_requires() {
        let parser = TypeScriptParser::new();
        let ctx = ParseContext::new("src/server.js", SAMPLE_JS)
            .with_project("ws:p:web:", "Web");
        let parsed = parser.parse(&ctx).expect("parse JS");

        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/api/orders"));
        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "POST:/api/orders"));
        assert!(parsed
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::Exposes));
        assert!(parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "express"));
        assert!(parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::Triggers && r.target_name == "listOrders"));
        assert!(parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "saveOrder"));
    }

    #[test]
    fn extracts_scopes_parameters_call_literals_and_call_arguments() {
        let src = r#"
export async function processBatch(items: string[], maxRetries?: number) {
    for (const item of items) {
        if (item.length > 0) {
            try {
                console.log("processing", item, 42);
                queue.send(this, item, maxRetries);
            } catch (err) {
                // intentionally ignored
            }
        }
    }
    try {
        riskyOp();
    } catch (e) {}
    switch (items.length) {
        case 0:
            return;
    }
}
"#;
        let ctx = ParseContext::new("src/batch.ts", src).with_project("ws:p:core:", "Core");
        let parsed = TypeScriptParser::new().parse(&ctx).expect("parse batch.ts");

        // Layer 3 emits FnParamSignal + CallSliceSignal for Layer 5 SemanticArgumentPropagator
        assert!(parsed.fn_params.iter().any(|p| {
            p.name == "maxRetries" && p.data_type == "number" && p.index == 1
        }));

        // Scopes
        let scopes: Vec<&ExtractedNode> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Scope)
            .collect();
        assert!(scopes.iter().any(|s| s.prop("scope_kind") == Some(&Value::from("loop"))));
        assert!(scopes.iter().any(|s| s.prop("scope_kind") == Some(&Value::from("branch"))));
        assert!(scopes.iter().any(|s| s.name == "switch"));

        // Commented empty catch vs bare empty catch
        let catches: Vec<&ExtractedNode> = scopes
            .iter()
            .copied()
            .filter(|s| s.prop("scope_kind") == Some(&Value::from("catch")))
            .collect();
        assert_eq!(catches.len(), 2, "expected 2 catch scopes");
        assert!(catches.iter().any(|c| {
            c.prop("is_empty") == Some(&Value::Bool(true))
                && c.prop("has_comment") == Some(&Value::Bool(true))
        }));
        assert!(catches.iter().any(|c| {
            c.prop("is_empty") == Some(&Value::Bool(true))
                && c.prop("has_comment") == Some(&Value::Bool(false))
        }));

        // CallLiterals
        let lits: Vec<&ExtractedNode> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::CallLiteral)
            .collect();
        assert!(lits.iter().any(|l| l.name == "processing" && l.prop("role") == Some(&Value::from("Logging"))));
        assert!(!lits.iter().any(|l| l.name == "42"));

        // Sink-scoped CallArguments: positional sink arg 0 (`{callee}[0]`), skipping `this`
        let args: Vec<&ExtractedNode> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::CallArgument)
            .collect();
        assert!(
            !args.iter().any(|a| a.prop("expression") == Some(&Value::from("this"))),
            "must skip trivial `this`"
        );
    }

    #[test]
    fn extracts_full_members_for_interfaces_type_aliases_enums_objects_and_classes() {
        let src = r#"
export enum Status {
    Pending = 'PENDING',
    Active = 'ACTIVE',
    Archived,
}

export interface JobConfig {
    readonly id: string;
    retries: number;
    run(payload: string): Promise<void>;
}

export type CachePolicy = {
    ttlSeconds: number;
    namespace: string;
};

export const AppConfig = {
    port: 8080,
    database: {
        host: 'localhost',
    },
    formatUrl: (path: string) => `https://example.com/${path}`,
    async healthCheck() {
        return true;
    },
};

export class Worker {
    private concurrency: number = 4;
    onMessage = (msg: string) => {
        const normalize = (s: string) => s.trim();
        return normalize(msg);
    };
}
"#;
        let ctx = ParseContext::new("src/config.ts", src).with_project("ws:p:core:", "Core");
        let parsed = TypeScriptParser::new().parse(&ctx).expect("parse config.ts");

        let members: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Member)
            .map(|n| n.name.as_str())
            .collect();

        // Enum members and interface/type properties are not standalone Member nodes (matching C# TypeScriptSyntaxAdapter).
        assert!(!members.contains(&"Pending"), "members: {members:?}");
        assert!(!members.contains(&"id"), "members: {members:?}");

        // Top-level const object variable (without emitting raw object-literal pair keys as Members)
        assert!(members.contains(&"AppConfig"), "members: {members:?}");
        assert!(!members.contains(&"port"), "object-literal keys should not be Member: {members:?}");

        // Class field
        assert!(members.contains(&"concurrency"), "members: {members:?}");

        // Functions: interface method_signature, object arrow + method, class arrow, nested arrow
        let fns: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Function)
            .map(|n| n.name.as_str())
            .collect();
        assert!(fns.contains(&"run"), "fns: {fns:?}");
        assert!(fns.contains(&"AppConfig.formatUrl"), "fns: {fns:?}");
        assert!(fns.contains(&"AppConfig.healthCheck"), "fns: {fns:?}");
        assert!(fns.contains(&"onMessage"), "fns: {fns:?}");
        assert!(fns.contains(&"normalize"), "fns: {fns:?}");
    }

    #[test]
    fn integrates_nestjs_typeorm_redis_axios_and_cf_workers() {
        let nest_src = r#"
import { Controller, Get, Post } from '@nestjs/common';
import { Entity, Column } from 'typeorm';
import Redis from 'ioredis';
import axios from 'axios';

@Entity('candidates')
export class CandidateEntity {
    @Column()
    email: string;
}

@Controller('api/candidates')
export class CandidatesController {
    constructor(private readonly redis: Redis) {}

    @Get(':id')
    async getCandidate(id: string) {
        const cached = await this.redis.hget('candidates', id);
        if (!cached) {
            await axios.get('https://billing.internal/v1/status');
        }
        return cached;
    }

    @Post()
    async createCandidate() {
        return { ok: true };
    }
}
"#;
        let ctx = ParseContext::new("src/candidates.controller.ts", nest_src)
            .with_project("ws:p:ats:", "Ats");
        let parsed = TypeScriptParser::new().parse(&ctx).expect("parse nest");

        // NestJS endpoints
        let endpoints: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            endpoints.contains(&"GET:/api/candidates/:id"),
            "endpoints: {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"POST:/api/candidates"),
            "endpoints: {endpoints:?}"
        );

        // TypeORM Table
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Table && n.name == "candidates"),
            "expected TypeORM Table `candidates`"
        );

        // Redis Database
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Database),
            "expected Redis Database node"
        );

        // Axios ExternalService
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::ExternalService),
            "expected Axios ExternalService node"
        );

        // Cloudflare Worker entrypoints + service binding
        let cf_src = r#"
export default {
    async fetch(request: Request, env: Env) {
        return env.AUTH_SERVICE.fetch(request);
    },
    async queue(batch: MessageBatch, env: Env) {
        console.log(batch.messages.length);
    }
};
"#;
        let cf_ctx = ParseContext::new("src/worker.ts", cf_src).with_project("ws:p:edge:", "Edge");
        let cf_parsed = TypeScriptParser::new().parse(&cf_ctx).expect("parse cf worker");
        assert!(
            cf_parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::EntryPoint),
            "expected CF Worker EntryPoint"
        );
        assert!(
            cf_parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::ExternalService),
            "expected CF Worker service binding ExternalService"
        );
    }

    #[test]
    fn calibrates_ast_noise_in_test_files_and_trivial_calls() {
        let src = r#"
export function runWorkflow(items: string[], userId: string) {
    const mapped = items.map(x => x.trim());
    console.log("x", userId, 0, 1, -1);
    Math.max(1, 2);
    mapped.push(userId);
    formatLabel(userId);
    repo.save(userId, "active-state", 99);
}
"#;
        // 1. Non-test file: emits Layer 3 CallSliceSignal + FnParamSignal for Layer 5 propagator,
        //    and skips trivial CallLiterals (`"x"`, `0`, `1`, `-1`).
        let prod_ctx = ParseContext::new("src/workflow.ts", src);
        let prod_parsed = TypeScriptParser::new().parse(&prod_ctx).expect("parse prod");
        assert!(
            prod_parsed.call_slices.iter().any(|s| s.callee == "repo.save" && s.arg_index == 0),
            "expected repo.save[0] call slice, got: {:?}",
            prod_parsed.call_slices
        );
        assert!(
            prod_parsed.fn_params.iter().any(|p| p.name == "userId"),
            "expected userId param signal, got: {:?}",
            prod_parsed.fn_params
        );

        let prod_lits: Vec<&str> = prod_parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::CallLiteral)
            .map(|n| n.name.as_str())
            .collect();
        assert!(!prod_lits.contains(&"99"));
        assert!(!prod_lits.contains(&"0"));
        assert!(!prod_lits.contains(&"1"));
        assert!(!prod_lits.contains(&"-1"));

        // 2. Test file: skips Scope, Parameter, CallLiteral, and CallArgument nodes entirely.
        let test_ctx = ParseContext::new("src/workflow.spec.ts", src);
        let test_parsed = TypeScriptParser::new().parse(&test_ctx).expect("parse spec");
        assert!(!test_parsed.nodes.iter().any(|n| matches!(
            n.kind,
            NodeKind::Scope | NodeKind::Parameter | NodeKind::CallLiteral | NodeKind::CallArgument
        )));
    }

    #[test]
    fn supports_mts_and_cts_typescript_module_extensions() {
        let parser = TypeScriptParser::new();
        let exts = parser.extensions();
        assert!(exts.contains(&"mts"), "missing .mts extension: {exts:?}");
        assert!(exts.contains(&"cts"), "missing .cts extension: {exts:?}");

        let mts_src = r#"
export interface ModuleConfig {
    readonly retries: number;
}
export async function loadConfig(key: string): Promise<ModuleConfig> {
    const raw = await cache.get(key);
    return JSON.parse(raw) as ModuleConfig;
}
"#;
        let mts_ctx = ParseContext::new("src/config.mts", mts_src);
        let mts_parsed = parser.parse(&mts_ctx).expect("parse .mts");
        assert_eq!(mts_parsed.language, "typescript");
        assert!(mts_parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "ModuleConfig"));
        assert!(mts_parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "loadConfig"));
        assert!(
            !mts_parsed.nodes.iter().any(|n| n.kind == NodeKind::ScanIssue),
            "valid .mts should have 0 ScanIssue nodes"
        );

        let cts_ctx = ParseContext::new("src/config.cts", mts_src);
        let cts_parsed = parser.parse(&cts_ctx).expect("parse .cts");
        assert_eq!(cts_parsed.language, "typescript");
        assert!(cts_parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "ModuleConfig"));
    }

    #[test]
    fn emits_scan_issue_nodes_for_syntax_errors_capped_at_three() {
        let broken_src = r#"
export function brokenOne() {
    const a = ;
    const b = ;
    const c = ;
    const d = ;
}
"#;
        let ctx = ParseContext::new("src/integrations/libs/listener/t.ts", broken_src);
        let parsed = TypeScriptParser::new().parse(&ctx).expect("parse broken TS");

        let issues: Vec<&ExtractedNode> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::ScanIssue)
            .collect();
        assert!(
            !issues.is_empty() && issues.len() <= MAX_SYNTAX_ISSUES_PER_FILE,
            "expected 1..=3 ScanIssue nodes, got {}: {issues:?}",
            issues.len()
        );
        for issue in &issues {
            assert_eq!(issue.name, "SyntaxError");
            assert!(
                issue.id.starts_with("ws:issue:src/integrations/libs/listener/t.ts:"),
                "unexpected issue id: {}",
                issue.id
            );
            assert_eq!(issue.prop("category"), Some(&Value::from("syntax_error")));
            assert_eq!(issue.prop("severity"), Some(&Value::from("warning")));
            assert!(issue.prop("line").and_then(|v| v.as_u64()).unwrap_or(0) >= 1);
            assert!(issue.prop("column").and_then(|v| v.as_u64()).unwrap_or(0) >= 1);
            let msg = issue
                .prop("message")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            assert!(
                msg.starts_with("Syntax error in ") && msg.contains(" near '"),
                "unexpected syntax error message: {msg}"
            );
        }
    }

    #[test]
    fn emits_parameters_for_decorated_and_sink_referenced_params_only() {
        let src = r#"
export class OrdersController {
    constructor(
        @Inject('DB_POOL') private readonly pool: any,
        private readonly unusedHelper: any,
    ) {}

    async updateOrder(
        @Param('id') id: string,
        @Body() payload: CreateOrderDto,
        @Query('dryRun') dryRun: boolean,
        @Headers('x-trace') traceId: string,
        internalFlag: boolean,
        dbTable: string,
    ) {
        if (internalFlag) {
            helperFn(internalFlag);
        }
        return await this.pool.query('UPDATE orders SET data = $1', dbTable);
    }
}
"#;
        let ctx = ParseContext::new("src/orders.controller.ts", src);
        let parsed = TypeScriptParser::new().parse(&ctx).expect("parse controller");

        // Layer 3 records all FnParamSignals and colors `pool.query[0]` via PlatformParameterCatalog,
        // while tracking `pool.query[1]` -> `dbTable` param index 5 for Layer 5 propagation.
        assert!(
            parsed.fn_params.iter().any(|p| p.name == "dbTable" && p.index == 5),
            "expected dbTable param signal: {:?}",
            parsed.fn_params
        );
        assert!(
            parsed
                .call_slices
                .iter()
                .any(|s| s.callee == "pool.query" && s.arg_index == 0 && s.nature.is_some()),
            "expected colored pool.query[0] slice: {:?}",
            parsed.call_slices
        );
        assert!(
            parsed
                .call_slices
                .iter()
                .any(|s| s.callee == "pool.query" && s.arg_index == 1 && s.referenced_param_index == Some(5)),
            "expected pool.query[1] to reference dbTable (index 5): {:?}",
            parsed.call_slices
        );
    }
