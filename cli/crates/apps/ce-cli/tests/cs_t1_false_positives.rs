//! Ported from `FalsePositiveRegressionTests.cs` (remaining 12 methods; 6 already in `cs_ported_tier1.rs`).
//!
//! Covers:
//! - GraphQL SDL non-root blocks, shorthand/named operations, aliases/inline-fragments/directives/interpolations
//! - React/Next vs NestJS SSR vs Vite React classification
//! - Sourceless nested manifests, Mintlify docs classification, BullMQ enum queue resolution
//! - Provenance-safe ExternalService filtering, sibling Next.js BFF non-cross-linking,
//!   shared helpers outside app/**/route.ts, Salesforce SOQL non-relational check, and phantom purge behavior.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::NodeKind;
use ce_parser_common::CommonPlatform;
use ce_parser_common::graphql::GraphqlParser;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_sdk::{FileParser, ParseContext as SdkParseContext, ParserRegistry};
use ce_storage::GraphStore;
use ce_uast::{FunctionSyntaxKind, NodePayload, TypeSyntaxKind};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&InfraPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t1_fp_{tag}_{}_{}",
            std::process::id(),
            seq
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let db = base.join(".ce_test_graph.db");
        Self { root: base, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn scan(&self) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

fn build_twenty_monorepo(tag: &str) -> TempWorkspace {
    let ws = TempWorkspace::new(tag);
    ws.write(
        "package.json",
        r#"{ "name": "acme-monorepo", "private": true, "workspaces": ["packages/*"], "devDependencies": { "@nx/react": "20.0.0" } }"#,
    );
    ws.write("nx.json", "{}");

    ws.write(
        "packages/server/package.json",
        r#"{ "name": "acme-server", "scripts": { "start:prod": "node dist/main" }, "dependencies": { "@nestjs/core": "10.0.0", "@nestjs/common": "10.0.0", "react": "18.0.0", "react-dom": "18.0.0" } }"#,
    );
    ws.write("packages/server/project.json", r#"{ "projectType": "application" }"#);
    ws.write("packages/server/nest-cli.json", "{}");
    ws.write(
        "packages/server/src/main.ts",
        "import { NestFactory } from '@nestjs/core';\nasync function bootstrap() { const app = await NestFactory.create({}); await app.listen(3000); }\nbootstrap();\n",
    );
    ws.write(
        "packages/server/src/templates/app-deps/package.json",
        r#"{ "name": "app-deps-template", "dependencies": { "react": "18.0.0" } }"#,
    );
    ws.write("packages/server/src/templates/app-deps/yarn.lock", "# lockfile\n");

    ws.write(
        "packages/smoke/package.json",
        r#"{ "name": "acme-e2e", "devDependencies": { "@playwright/test": "1.40.0" } }"#,
    );
    ws.write("packages/smoke/project.json", r#"{ "projectType": "application" }"#);
    ws.write(
        "packages/smoke/tests/login.spec.ts",
        "import { test } from '@playwright/test';\ntest('login', async () => {});\n",
    );

    ws.write(
        "packages/apps/fixtures/minimal-app/package.json",
        r#"{ "name": "minimal-app", "dependencies": { "react": "18.0.0" } }"#,
    );
    ws.write(
        "packages/apps/fixtures/minimal-app/index.ts",
        "export const app = {};\n",
    );

    ws.write(
        "packages/acme-docs/package.json",
        r#"{ "name": "acme-docs", "scripts": { "mintlify": "npx mintlify" }, "devDependencies": { "@mdx-js/mdx": "3.1.1" } }"#,
    );
    ws.write(
        "packages/acme-docs/project.json",
        r#"{ "projectType": "application", "tags": ["scope:docs"] }"#,
    );
    ws.write(
        "packages/acme-docs/scripts/lint-mdx.ts",
        "export const lint = () => true;\n",
    );

    ws.write(
        "packages/server/src/queues/message-queue.constants.ts",
        "export enum MessageQueue { emailQueue = 'email-queue', messagingQueue = 'messaging-queue' }\n",
    );
    ws.write(
        "packages/server/src/queues/email.sender.ts",
        r#"
import { Injectable } from '@nestjs/common';
import { InjectQueue } from '@nestjs/bullmq';
import { MessageQueue } from './message-queue.constants';
@Injectable()
export class EmailSenderService {
    constructor(@InjectQueue(MessageQueue.emailQueue) private readonly emailQueue: Queue) {}
    async sendWelcomeEmail(to: string) {
        await this.emailQueue.add('SendEmailJob', { to });
    }
}
"#,
    );
    ws.write(
        "packages/server/src/queues/email.processor.ts",
        r#"
import { Processor } from '@nestjs/bullmq';
import { MessageQueue } from './message-queue.constants';
@Processor(MessageQueue.emailQueue)
export class EmailProcessor {
    async process() {}
}
"#,
    );

    ws
}

// ============================================================================
// 1-3: GraphQL Parsing Tests
// ============================================================================

#[test]
fn graphql_sdl_non_root_blocks_are_not_parsed_as_anonymous_queries() {
    let sdl = r#"
scalar UUID
input CreateCompanyInput { id: UUID! name: String }
enum Status { ACTIVE INACTIVE }
interface Node { id: UUID! }
schema { query: Query mutation: Mutation }
type Company implements Node { id: UUID! name: String }
type Query { company(id: UUID!): Company companies: [Company!]! }
type Mutation { createCompany(input: CreateCompanyInput!): Company }
"#;

    let ctx = SdkParseContext::new("schema.graphql", sdl);
    let (arena, _) = GraphqlParser.parse_to_uast(&ctx).expect("parse graphql sdl");

    let ops: Vec<&str> = arena
        .nodes
        .iter()
        .filter_map(|n| match &n.payload {
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name,
                ..
            } => Some(name.as_trimmed(sdl)),
            _ => None,
        })
        .collect();
    assert!(
        ops.is_empty(),
        "SDL input/enum/interface/schema blocks must not become executable operations; got {ops:?}"
    );

    let resolver_methods: BTreeSet<&str> = arena
        .nodes
        .iter()
        .filter_map(|n| match &n.payload {
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Method,
                name,
                ..
            } => Some(name.as_trimmed(sdl)),
            _ => None,
        })
        .collect();
    assert_eq!(
        resolver_methods,
        BTreeSet::from(["company", "companies", "createCompany"]),
        "expected SDL root fields on Query and Mutation"
    );
}

#[test]
fn graphql_shorthand_and_named_operations_are_still_extracted() {
    let doc = r#"
{ me { id } }
{ viewer { name } }
query GetCompany($id: UUID!) { company(id: $id) { id } }
mutation { deleteCompany(id: "1") { id } }
"#;

    let ctx = SdkParseContext::new("ops.graphql", doc);
    let (arena, _) = GraphqlParser.parse_to_uast(&ctx).expect("parse graphql ops");

    let op_names: Vec<&str> = arena
        .nodes
        .iter()
        .filter_map(|n| match &n.payload {
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name,
                ..
            } => Some(name.as_trimmed(doc)),
            _ => None,
        })
        .collect();
    assert_eq!(op_names.len(), 4, "expected 4 operations; got {op_names:?}");
    assert!(op_names.contains(&"GetCompany"));

    let root_fields: BTreeSet<&str> = arena
        .nodes
        .iter()
        .filter_map(|n| match &n.payload {
            NodePayload::CallExpression { method, .. } => Some(method.as_trimmed(doc)),
            _ => None,
        })
        .collect();
    assert_eq!(
        root_fields,
        BTreeSet::from(["me", "viewer", "company", "deleteCompany"]),
        "expected root fields from shorthand and named operations"
    );
}

#[test]
fn graphql_aliases_inline_fragments_directives_and_template_interpolations_are_parsed_correctly() {
    let doc = concat!(
        "# Comment before block string\n",
        "\"\"\"\n",
        "Multi-line description with { braces } and query fake { shouldNotMatch }\n",
        "\"\"\"\n",
        "query GetWorkspaceDashboard($id: ID!) @cached {\n",
        "    primaryWorkspace: workspace(id: $id) @include(if: true) {\n",
        "        id\n",
        "        ...WorkspaceFields\n",
        "    }\n",
        "    ... on Query {\n",
        "        currentUser { id }\n",
        "    }\n",
        "    __typename\n",
        "}\n",
        "${WORKSPACE_FIELDS_FRAGMENT}\n",
        "extend type Subscription {\n",
        "    workspaceUpdated(workspaceId: ID!): Workspace! @auth\n",
        "}\n",
    );

    let ctx = SdkParseContext::new("dashboard.graphql", doc);
    let (arena, _) = GraphqlParser.parse_to_uast(&ctx).expect("parse graphql doc");

    let ops: Vec<(&str, u32, u32)> = arena
        .nodes
        .iter()
        .filter_map(|n| match &n.payload {
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name,
                ..
            } => {
                let (sl, el) = n.span.line_range_1based();
                Some((name.as_trimmed(doc), sl, el))
            }
            _ => None,
        })
        .collect();
    assert_eq!(ops.len(), 1, "expected exactly 1 operation; got {ops:?}");
    assert_eq!(ops[0].0, "GetWorkspaceDashboard");
    assert_eq!(ops[0].1, 5);
    assert_eq!(ops[0].2, 14);

    let root_fields: BTreeSet<&str> = arena
        .nodes
        .iter()
        .filter_map(|n| match &n.payload {
            NodePayload::CallExpression { method, .. } => Some(method.as_trimmed(doc)),
            _ => None,
        })
        .collect();
    assert!(root_fields.contains("workspace"), "missing aliased workspace field; got {root_fields:?}");
    assert!(
        root_fields.contains("currentUser"),
        "missing inline-fragment currentUser field; got {root_fields:?}"
    );

    let sub_fields: Vec<(&str, Option<&str>)> = arena
        .nodes
        .iter()
        .filter_map(|n| match &n.payload {
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Method,
                name,
                return_type,
                ..
            } => {
                let rt = return_type.and_then(|id| match &arena.get(id)?.payload {
                    NodePayload::TypeReference { name, .. } => Some(name.as_trimmed(doc)),
                    _ => None,
                });
                Some((name.as_trimmed(doc), rt))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        sub_fields,
        vec![("workspaceUpdated", Some("Workspace"))],
        "expected extend type Subscription field workspaceUpdated: Workspace"
    );

    let types: Vec<&str> = arena
        .nodes
        .iter()
        .filter_map(|n| match &n.payload {
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::GraphQlType,
                name,
                ..
            } => Some(name.as_trimmed(doc)),
            _ => None,
        })
        .collect();
    assert!(types.contains(&"Subscription"), "expected Subscription type; got {types:?}");
}

// ============================================================================
// 4-5: ReactNext NestJS SSR vs Vite React Frontend Classification
// ============================================================================

#[test]
fn react_next_nest_server_with_react_for_ssr_is_not_a_frontend() {
    let ws = TempWorkspace::new("nest_ssr_not_fe");
    ws.write(
        "packages/server/package.json",
        r#"{ "name": "server", "dependencies": { "@nestjs/core": "10.0.0", "@nestjs/common": "10.0.0", "react": "18.0.0", "react-dom": "18.0.0", "@react-pdf/renderer": "3.0.0" } }"#,
    );
    ws.write("packages/server/nest-cli.json", "{}");
    ws.write(
        "packages/server/project.json",
        r#"{ "name": "server", "projectType": "application" }"#,
    );
    ws.write(
        "packages/server/src/main.ts",
        "import { NestFactory } from '@nestjs/core';\nasync function bootstrap() { const app = await NestFactory.create({}); await app.listen(3000); }\nbootstrap();\n",
    );

    let store = ws.scan();
    let roles: BTreeMap<String, String> = query_pairs(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Service','App','Worker','CliTool','Library','TestSuite'] RETURN n.name, labels(n)[0]",
    )
    .into_iter()
    .collect();

    assert_ne!(
        roles.get("server").map(String::as_str),
        Some("App"),
        "NestJS server with React SSR dependencies must not be classified as Frontend App; got {roles:?}"
    );
    assert_eq!(
        roles.get("server").map(String::as_str),
        Some("Service"),
        "NestJS server must be classified as Service; got {roles:?}"
    );
}

#[test]
fn react_next_vite_react_app_is_still_a_frontend() {
    let ws = TempWorkspace::new("vite_react_fe");
    ws.write(
        "packages/front/package.json",
        r#"{ "name": "front", "dependencies": { "react": "18.0.0", "react-dom": "18.0.0" }, "devDependencies": { "vite": "5.0.0", "@vitejs/plugin-react": "4.0.0" } }"#,
    );
    ws.write("packages/front/index.html", "<!doctype html><html><body><div id=\"root\"></div></body></html>");
    ws.write(
        "packages/front/src/App.tsx",
        "export function App() { return <div>Hello</div>; }\n",
    );

    let store = ws.scan();
    let roles: BTreeMap<String, String> = query_pairs(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Service','App','Worker','CliTool','Library','TestSuite'] RETURN n.name, labels(n)[0]",
    )
    .into_iter()
    .collect();

    assert_eq!(
        roles.get("front").map(String::as_str),
        Some("App"),
        "Vite + React app must be classified as App (FrontendApp); got {roles:?}"
    );
}

// ============================================================================
// 6-8: Monorepo Classification & BullMQ Enum Queue Tests
// ============================================================================

#[test]
fn sourceless_nested_manifest_is_not_a_project() {
    let ws = build_twenty_monorepo("sourceless_manifest");
    let store = ws.scan();
    let projects = query_strings(&store, "MATCH (p:Project) RETURN p.name");
    assert!(
        !projects.iter().any(|p| p == "app-deps-template"),
        "sourceless nested template manifest must not become a Project; got {projects:?}"
    );
}

#[test]
fn docs_site_with_mintlify_is_classified_as_docs_not_service() {
    let ws = build_twenty_monorepo("mintlify_docs");
    let store = ws.scan();
    let project_roles: BTreeMap<String, String> = query_pairs(
        &store,
        "MATCH (p:Project) RETURN p.name, coalesce(p.primary_role, p.role)",
    )
    .into_iter()
    .collect();

    assert_eq!(
        project_roles.get("acme-docs").map(String::as_str),
        Some("Docs"),
        "Mintlify docs site must classify as Docs; got {project_roles:?}"
    );

    let child_roles: BTreeMap<String, String> = query_pairs(
        &store,
        "MATCH (n) WHERE labels(n)[0] IN ['Service','App','Worker','CliTool','Library','SharedLibrary','TestSuite'] RETURN n.name, labels(n)[0]",
    )
    .into_iter()
    .collect();
    assert!(
        !child_roles.contains_key("acme-docs"),
        "Docs project must not emit runtime/library ProjectRole child nodes; got {child_roles:?}"
    );
}

#[test]
fn bullmq_custom_wrapper_and_processor_emit_publishes_and_subscribes_to_resolved_enum_queue() {
    let ws = build_twenty_monorepo("bullmq_enum");
    let store = ws.scan();

    let pub_topics = query_strings(
        &store,
        "MATCH (t:Topic)-[:PUBLISHED_BY]->(fn) RETURN t.name",
    );
    let pub_to_topics = query_strings(
        &store,
        "MATCH (fn)-[:PUBLISHES|PUBLISHES_TO]->(t:Topic) RETURN t.name",
    );
    let sub_topics = query_strings(
        &store,
        "MATCH (t:Topic)-[:SUBSCRIBED_BY]->(cls) RETURN t.name",
    );
    let sub_to_topics = query_strings(
        &store,
        "MATCH (cls)-[:SUBSCRIBES|SUBSCRIBES_TO|CONSUMES]->(t:Topic) RETURN t.name",
    );

    assert!(
        pub_topics.iter().any(|t| t == "email-queue")
            || pub_to_topics.iter().any(|t| t == "email-queue"),
        "expected publish edge to resolved enum queue 'email-queue'; published_by={pub_topics:?}, publishes={pub_to_topics:?}"
    );
    assert!(
        sub_topics.iter().any(|t| t == "email-queue")
            || sub_to_topics.iter().any(|t| t == "email-queue"),
        "expected subscribe edge to resolved enum queue 'email-queue'; subscribed_by={sub_topics:?}, subscribes={sub_to_topics:?}"
    );
}

// ============================================================================
// 9-12: ServiceAndEndpointIdentificationRegressionTests
// ============================================================================

fn build_ident_regression_ws(tag: &str) -> TempWorkspace {
    let ws = TempWorkspace::new(tag);
    ws.write(
        "package.json",
        r#"{ "name": "acme-web-monorepo", "private": true, "dependencies": { "next": "15.0.0", "react": "19.0.0", "react-dom": "19.0.0", "graphql-request": "7.0.0", "libphonenumber-js": "1.11.0" } }"#,
    );
    ws.write("nx.json", "{}");

    ws.write("shared/project.json", r#"{ "name": "shared", "projectType": "library" }"#);
    ws.write(
        "shared/src/http/apiFetch.ts",
        r#"
/**
 * @example
 * const baseUrl = "https://jsdoc-comment-leak.example.com";
 */
export const apiFetch = async (url: string) => {
    const res = await fetch(url.trim(), { method: 'GET' });
    return res.json();
};
"#,
    );
    ws.write(
        "shared/src/http/apiFetch.test.ts",
        "export const MOCK_API_URL = 'https://mock-upstream.example.com';\nexport const url = 'https://external-fixture.com/api/test';\n",
    );
    ws.write(
        "shared/src/catalog/getItemByIdAction.ts",
        r#"
declare const config: { catalogUrls?: { getItemById?: string }; widget?: { signinUrl?: string } };
export async function getItemByIdAction(itemId: string) {
    const getItemByIdUrl = config.catalogUrls?.getItemById;
    const target = `${getItemByIdUrl}/${itemId}`;
    await fetch(target);
    await fetch(`${config.widget.signinUrl}`);
}
"#,
    );
    ws.write(
        "shared/src/routes/sharedSearchRouteHelper.ts",
        r#"
import { NextRequest, NextResponse } from 'next/server';
export async function GET(req: NextRequest) {
    return NextResponse.json({ ok: true });
}
"#,
    );
    ws.write(
        "shared/src/phone/validatePhone.ts",
        r#"
import { parsePhoneNumberFromString } from 'libphonenumber-js';
export function isValidPhone(raw: string) {
    return Boolean(parsePhoneNumberFromString(raw));
}
"#,
    );

    ws.write(
        "apps/portal-alpha/project.json",
        r#"{ "name": "portal-alpha", "projectType": "application" }"#,
    );
    ws.write(
        "apps/portal-alpha/entity.datadog.yaml",
        r#"
apiVersion: v3
kind: service
metadata:
  name: portal-alpha
  links:
    - name: source
      url: https://github.com/AcmeOrg/acme-web-monorepo
  contacts:
    - type: microsoft-teams
      contact: https://teams.microsoft.com/l/channel/19%3Aabc/Alpha
integrations:
  pagerduty:
    serviceURL: https://acme.pagerduty.com/service-directory/P12345
"#,
    );
    ws.write(
        "apps/portal-alpha/src/app/api/auth/logout/route.ts",
        "import { NextResponse } from 'next/server';\nexport async function POST() { return NextResponse.json({ ok: true }); }\n",
    );
    ws.write(
        "apps/portal-alpha/src/features/account/useHistory.ts",
        r#"
import { GraphQLClient } from 'graphql-request';
const GET_ITEMS_QUERY = 'query GetItems { items { id } }';
export async function loadHistory(client: GraphQLClient) {
    await fetch('/api/auth/logout', { method: 'POST' });
    await fetch('/api/unmatched-internal-history');
    await client.request(GET_ITEMS_QUERY, { limit: 10 });
    await fetch('https://api.stripe.com/v1/charges');
}
"#,
    );

    ws.write(
        "apps/portal-beta/project.json",
        r#"{ "name": "portal-beta", "projectType": "application" }"#,
    );
    ws.write(
        "apps/portal-beta/src/app/api/auth/logout/route.ts",
        "import { NextResponse } from 'next/server';\nexport async function POST() { return NextResponse.json({ ok: true }); }\n",
    );
    ws.write(
        "apps/portal-beta/src/app/api/auth/email-verify/route.ts",
        "import { NextResponse } from 'next/server';\nexport async function POST() { return NextResponse.json({ ok: true }); }\n",
    );
    ws.write(
        "apps/portal-beta/src/features/verify/verifyClient.ts",
        "export async function triggerVerify() {\n    await fetch('/api/auth/email-verify', { method: 'POST' });\n}\n",
    );

    ws.write(
        "workers/faq-sync/project.json",
        r#"{ "name": "faq-sync", "projectType": "application" }"#,
    );
    ws.write(
        "workers/faq-sync/src/salesforce.ts",
        r#"
function resolveDynamicBaseUrl(): string { return process.env.SYNC_UPSTREAM_URL || ''; }
export async function buildKnowledgeSoql() {
    const baseUrl = resolveDynamicBaseUrl();
    const queryUrl = new URL(baseUrl);
    await fetch(queryUrl);
    return "SELECT Id, Title FROM Knowledge__kav WHERE PublishStatus = 'Online' WITH DATA CATEGORY Brand__c ABOVE All__c";
}
"#,
    );

    ws
}

#[test]
fn external_services_contain_only_verified_external_targets_without_catalog_or_identifier_pollution() {
    let ws = build_ident_regression_ws("ext_svc_purity");
    let store = ws.scan();
    let names = query_strings(&store, "MATCH (e:ExternalService) RETURN e.name");

    assert!(
        names.iter().any(|n| n.to_ascii_lowercase().contains("stripe.com")),
        "real external HTTPS endpoint (api.stripe.com) must be retained; got {names:?}"
    );
    for forbidden in [
        "l",
        "AcmeOrg",
        "service-directory",
        "external-fixture.com",
        "jsdoc-comment-leak.example.com",
        "mock-upstream.example.com",
        "getitembyid",
        "widget.signin",
        "get_items_query",
        "unmatched-internal-history",
        "BullMQ",
    ] {
        assert!(
            !names.iter().any(|n| n.eq_ignore_ascii_case(forbidden)),
            "phantom ExternalService '{forbidden}' must not appear; got {names:?}"
        );
    }
}

#[test]
fn sibling_frontend_apps_with_duplicate_relative_api_routes_do_not_cross_link() {
    let ws = build_ident_regression_ws("sibling_bff");
    let store = ws.scan();
    let deps = query_pairs(
        &store,
        "MATCH (p1:Project)-[:DEPENDS_ON]->(p2:Project) RETURN p1.name, p2.name",
    );

    let cross_frontend: Vec<_> = deps
        .into_iter()
        .filter(|(from, to)| {
            (from == "portal-alpha" && to == "portal-beta")
                || (from == "portal-beta" && to == "portal-alpha")
        })
        .collect();
    assert!(
        cross_frontend.is_empty(),
        "relative /api/auth/* calls in sibling Next.js apps must bind within their own app, never across sibling apps; got {cross_frontend:?}"
    );
}

#[test]
fn shared_helper_outside_next_app_dir_and_salesforce_soql_do_not_fabricate_endpoints_or_relational_databases() {
    let ws = build_ident_regression_ws("next_and_soql");
    let store = ws.scan();

    let ep_names = query_strings(&store, "MATCH (e:Endpoint) RETURN e.name");
    assert!(
        !ep_names.iter().any(|n| n == "GET:route"),
        "Next.js helper in shared/ outside app/**/route.ts must not emit fake GET:route endpoint; got {ep_names:?}"
    );
    assert!(
        ep_names.iter().any(|n| n == "POST:/api/auth/logout"),
        "expected POST:/api/auth/logout endpoint; got {ep_names:?}"
    );

    let dbs = query_strings(&store, "MATCH (d:Database) RETURN d.name");
    assert!(
        dbs.is_empty(),
        "Salesforce SOQL against Knowledge__kav must not fabricate a relational Database node; got {dbs:?}"
    );
}

#[test]
fn identify_phantom_external_services_to_purge_prunes_relative_and_unresolved_targets() {
    // Adapted from C# IdentifyPhantomExternalServicesToPurge_RecognizesSqliteNumericBooleanFlags:
    // ce2 does not expose PostIndexAnalyzer.IdentifyPhantomExternalServicesToPurge on SQLite string flags
    // because ConstantsPass + LateBindingPass prune unresolved SymbolExpr/TemplateExpr and RelativeRoute
    // targets cleanly in-memory before persistence. Verify end-to-end that relative `/api/profile` and
    // unresolved template `getProductById` are purged while `https://api.stripe.com/v1/charges` stays.
    let ws = TempWorkspace::new("phantom_purge");
    ws.write("package.json", r#"{"name": "app", "dependencies": {"next": "15.0.0"}}"#);
    ws.write(
        "src/client.ts",
        r#"
declare const cfg: { getProductById?: string };
export async function run(id: string) {
    await fetch('/api/profile');
    await fetch(`${cfg.getProductById}/${id}`);
    await fetch('https://api.stripe.com/v1/charges');
}
"#,
    );

    let store = ws.scan();
    let ext_names = query_strings(&store, "MATCH (e:ExternalService) RETURN lower(e.name)");
    assert!(
        ext_names.iter().any(|n| n.contains("stripe.com")),
        "expected real external service api.stripe.com to be retained; got {ext_names:?}"
    );
    assert!(
        !ext_names.iter().any(|n| n.contains("profile") || n.contains("getproductbyid")),
        "relative/unresolved phantom targets must be pruned; got {ext_names:?}"
    );

    // Also verify NodeKind::ExternalService exists in ontology.
    assert_eq!(NodeKind::ExternalService.label(), "ExternalService");
}
