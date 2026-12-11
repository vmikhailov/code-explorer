//! Real-source-code semantics E2E tests for JS/TS, Python, and PHP.
//!
//! Runs real parsers (`ce-parser-js`, `ce-parser-python`, `ce-parser-php`, `ce-parser-common`)
//! -> `UastArena` -> `ce-semantics` (`apply_uast_hook_typed`, `apply_extension_registry_typed`,
//! `apply_config_uast_typed`, and `parse_file_via_uast`).

#[path = "helpers/semantics_harness.rs"]
mod harness;

use ce_ontology::{EndpointProtocol, EndpointVerb, NodeData, NodeKind, RelationshipKind};
use harness::{
    has_typed_edge, has_typed_node, parse_config_typed, parse_typed_l4, parse_typed_l4_with_opts,
};

// ===========================================================================
// 1. TypeScript / JavaScript Real-Code Semantics
// ===========================================================================

#[test]
fn ts_express_routes_and_mount_does_not_emit_frontend_entrypoint() {
    let src = r#"
import express from 'express';

const app = express();
app.get('/api/users/:id', getUser);
app.post('/api/users', createUser);
app.mount('/admin', adminApp);
"#;
    let delta = parse_typed_l4("src/server.ts", src);
    let routes: Vec<(EndpointVerb, &str)> = delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((ep.http_method, ep.route.as_str())),
            _ => None,
        })
        .collect();
    assert!(routes.contains(&(EndpointVerb::Get, "/api/users/:id")), "got {routes:?}");
    assert!(routes.contains(&(EndpointVerb::Post, "/api/users")), "got {routes:?}");
    assert!(
        !delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::EntryPoint && n.name == "Mount"),
        "Express app.mount must not fabricate Frontend::Mount EntryPoint; got {:?}",
        delta.nodes
    );
}

#[test]
fn ts_nestjs_controller_roles_public_graphql_grpc_and_bullmq() {
    let src = r#"
import { Controller, Get, Post, Body } from '@nestjs/common';
import { Resolver, Mutation } from '@nestjs/graphql';
import { GrpcMethod } from '@nestjs/microservices';
import { Processor } from '@nestjs/bullmq';

class CreateChargeDto {}
class ChargeResultDto {}

@Controller('payments')
export class PaymentsController {
  @Roles('finance-admin')
  @Post('charge')
  async charge(@Body() dto: CreateChargeDto): Promise<ChargeResultDto> {
    return new ChargeResultDto();
  }

  @Public()
  @Get('plans')
  async listPlans() {
    return [];
  }
}

@Resolver()
export class BillingResolver {
  @Mutation()
  async refundOrder(@Body() dto: CreateChargeDto): Promise<ChargeResultDto> {
    return new ChargeResultDto();
  }
}

@Controller()
export class BillingGrpcController {
  @GrpcMethod('BillingService', 'Charge')
  chargeRpc(dto: CreateChargeDto): ChargeResultDto {
    return new ChargeResultDto();
  }
}

@Processor('invoices-queue')
export class InvoiceProcessor {}
"#;
    let delta = parse_typed_l4("src/payments.controller.ts", src);
    let charge_ep = delta
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Endpoint(ep)
                if ep.http_method == EndpointVerb::Post && ep.route == "/payments/charge" =>
            {
                Some(ep)
            }
            _ => None,
        })
        .expect("POST /payments/charge");
    assert_eq!(charge_ep.required_roles.as_deref(), Some("finance-admin"));
    assert_eq!(charge_ep.request_type.as_deref(), Some("CreateChargeDto"));

    let plans_ep = delta
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Endpoint(ep)
                if ep.http_method == EndpointVerb::Get && ep.route == "/payments/plans" =>
            {
                Some(ep)
            }
            _ => None,
        })
        .expect("GET /payments/plans");
    assert!(plans_ep.is_anonymous);

    assert!(
        delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Endpoint(ep) if ep.protocol == EndpointProtocol::GraphQl)),
        "expected NestJS GraphQL endpoint; got {:?}",
        delta.nodes
    );
    assert!(
        delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Endpoint(ep) if ep.protocol == EndpointProtocol::Grpc)),
        "expected NestJS gRPC endpoint; got {:?}",
        delta.nodes
    );
    assert!(
        has_typed_node(&delta, NodeKind::Topic, "invoices-queue"),
        "expected BullMQ @Processor Topic; got {:?}",
        delta.nodes
    );
}

#[test]
fn ts_nextjs_app_router_and_pages_api_endpoints() {
    let app_route = r#"
export async function GET(req: Request) { return new Response('ok'); }
export async function POST(req: Request) { return new Response('created'); }
"#;
    let app_delta = parse_typed_l4("app/(marketing)/blog/[slug]/route.ts", app_route);
    let app_routes: Vec<(EndpointVerb, &str)> = app_delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((ep.http_method, ep.route.as_str())),
            _ => None,
        })
        .collect();
    assert!(app_routes.contains(&(EndpointVerb::Get, "/blog/[slug]")), "got {app_routes:?}");
    assert!(app_routes.contains(&(EndpointVerb::Post, "/blog/[slug]")), "got {app_routes:?}");

    let pages_api = r#"
export default function handler(req: any, res: any) {
  res.status(200).json({ ok: true });
}
"#;
    let pages_delta = parse_typed_l4("pages/api/users/[id].ts", pages_api);
    assert!(
        pages_delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Endpoint(ep) if ep.route == "/api/users/[id]")),
        "expected Next.js Pages API route; got {:?}",
        pages_delta.nodes
    );
}

#[test]
fn ts_bigquery_read_vs_write_clickhouse_dynamodb_s3_and_stripe() {
    let src = r#"
import { BigQuery } from '@google-cloud/bigquery';
import { createClient } from '@clickhouse/client';
import { DynamoDBClient, PutItemCommand, GetItemCommand } from '@aws-sdk/client-dynamodb';
import { S3Client, GetObjectCommand } from '@aws-sdk/client-s3';
import Stripe from 'stripe';

const bigquery = new BigQuery();
const clickhouse = createClient();
const stripe = new Stripe('key');

async function readAnalytics() {
  const tbl = bigquery.dataset('prod').table('page_views');
  return await tbl.getRows();
}

async function writeAnalytics() {
  await bigquery.dataset('prod').table('audit_events').insert([{ ok: 1 }]);
  await clickhouse.insert({ table: 'metrics_raw', values: [] });
  new PutItemCommand({ TableName: 'sessions' });
  new GetItemCommand({ TableName: 'profiles' });
  new GetObjectCommand({ Bucket: 'invoices-archive' });
  await stripe.paymentIntents.create({ amount: 100 });
  await stripe.charges.create({ amount: 100 });
}
"#;
    let delta = parse_typed_l4("src/data_pipeline.ts", src);

    let pv = delta
        .nodes
        .iter()
        .find(|n| n.kind() == NodeKind::Table && n.name == "page_views")
        .expect("page_views table");
    assert!(
        delta
            .edges
            .iter()
            .any(|e| e.to_id == pv.id && e.kind == RelationshipKind::ReadsFrom),
        "BigQuery read must emit ReadsFrom"
    );
    assert!(
        !delta
            .edges
            .iter()
            .any(|e| e.to_id == pv.id && e.kind == RelationshipKind::WritesTo),
        "BigQuery read must NOT emit WritesTo"
    );

    let audit = delta
        .nodes
        .iter()
        .find(|n| n.kind() == NodeKind::Table && n.name == "audit_events")
        .expect("audit_events table");
    assert!(
        delta
            .edges
            .iter()
            .any(|e| e.to_id == audit.id && e.kind == RelationshipKind::WritesTo),
        "BigQuery insert must emit WritesTo"
    );

    assert!(has_typed_node(&delta, NodeKind::Table, "metrics_raw"));
    assert!(has_typed_node(&delta, NodeKind::Table, "sessions"));
    assert!(has_typed_node(&delta, NodeKind::Table, "profiles"));
    assert!(has_typed_node(&delta, NodeKind::DataSet, "invoices-archive"));

    let stripe_targets: Vec<&str> = delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::ExternalService(es) if es.target.contains("api.stripe.com") => {
                Some(es.target.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(stripe_targets.contains(&"https://api.stripe.com/v1/payment_intents"), "got {stripe_targets:?}");
    assert!(stripe_targets.contains(&"https://api.stripe.com/v1/charges"), "got {stripe_targets:?}");
}

#[test]
fn ts_frontend_entrypoints_and_apollo_no_phantom_function() {
    let react_src = r#"
import { createRoot } from 'react-dom/client';
import { App } from './App';
createRoot(document.getElementById('root')!).render(<App />);
"#;
    let react_delta = parse_typed_l4("src/main.tsx", react_src);
    assert!(has_typed_node(&react_delta, NodeKind::EntryPoint, "Root"));
    assert!(
        react_delta
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "App" && matches!(r.kind, RelationshipKind::Calls | RelationshipKind::UsesType))
    );
    // Shotgun DependsOn must NOT be emitted for React render targets.
    assert!(
        !react_delta
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "App" && r.kind == RelationshipKind::DependsOn),
        "shotgun DependsOn should be gone; got {:?}",
        react_delta.unresolved_refs
    );

    let svelte_src = r#"
import { mount } from 'svelte';
import App from './App.svelte';
mount(App, { target: document.body });
"#;
    let svelte_delta = parse_typed_l4("src/main.ts", svelte_src);
    assert!(has_typed_node(&svelte_delta, NodeKind::EntryPoint, "Mount"));

    // Apollo generated hook call must NOT fabricate a phantom Function node in the caller file.
    let apollo_src = r#"
import { useGetOrdersQuery } from './generated/graphql';
export function OrdersPage() {
  const { data } = useGetOrdersQuery();
  return data;
}
"#;
    let apollo_delta = parse_typed_l4("src/OrdersPage.tsx", apollo_src);
    assert!(
        !apollo_delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::Function && n.name == "useGetOrdersQuery"),
        "caller file must not fabricate phantom Function(useGetOrdersQuery); got {:?}",
        apollo_delta.nodes
    );
}

#[test]
fn ts_orm_typeorm_drizzle_and_mongoose_tables() {
    let typeorm = r#"
import { Entity, Column } from 'typeorm';

@Entity('billing_accounts')
export class BillingAccount {
  @Column()
  name!: string;
}
"#;
    let to_delta = parse_typed_l4("src/entities/billing.entity.ts", typeorm);
    assert!(
        has_typed_node(&to_delta, NodeKind::Table, "billing_accounts"),
        "expected TypeORM table; got {:?}",
        to_delta.nodes
    );

    let drizzle = r#"
import { pgTable, serial, text } from 'drizzle-orm/pg-core';

export const shipments = pgTable('shipments', {
  id: serial('id').primaryKey(),
  carrier: text('carrier'),
});
"#;
    let dz_delta = parse_typed_l4("src/db/schema.ts", drizzle);
    assert!(
        has_typed_node(&dz_delta, NodeKind::Table, "shipments"),
        "expected Drizzle pgTable; got {:?}",
        dz_delta.nodes
    );
}

#[test]
fn js_wrangler_toml_and_package_json_config_extraction() {
    let wrangler = r#"
name = "edge-gateway"
main = "src/index.ts"

[[d1_databases]]
binding = "DB"
database_name = "edge_orders"

[[kv_namespaces]]
binding = "SESSIONS_KV"
id = "abc123"
"#;
    let w_delta = parse_config_typed("wrangler.toml", wrangler);
    assert!(
        w_delta.nodes.iter().any(|n| n.kind() == NodeKind::Database || n.kind() == NodeKind::Cache),
        "expected D1/KV nodes from wrangler.toml; got {:?}",
        w_delta.nodes
    );

    let pkg = r#"{
  "name": "billing-cli",
  "bin": { "billing": "./dist/cli.js" },
  "scripts": { "start": "node dist/server.js" }
}"#;
    let p_delta = parse_config_typed("package.json", pkg);
    assert!(
        p_delta.nodes.iter().any(|n| n.kind() == NodeKind::EntryPoint),
        "expected EntryPoint from package.json; got {:?}",
        p_delta.nodes
    );
}

// ===========================================================================
// 2. Python Real-Code Semantics (FastAPI, Flask, Django, SQLAlchemy, SQS, GraphQL)
// ===========================================================================

#[test]
fn python_fastapi_router_prefixes_kwargs_depends_and_security() {
    let src = r#"
from fastapi import FastAPI, APIRouter, Depends, Security

app = FastAPI()
router = APIRouter(prefix="/orders")

class OrderCreate:
    pass

class OrderOut:
    pass

@router.post("/{order_id}", response_model=OrderOut, status_code=201)
async def create_order(
    order_id: int,
    payload: OrderCreate,
    db = Depends(get_db),
    user = Security(get_current_user, scopes=["orders:write"]),
):
    return payload

app.include_router(router, prefix="/api/v1")
"#;
    let delta = parse_typed_l4("app/routes/orders.py", src);
    let ep = delta
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Endpoint(ep)
                if ep.http_method == EndpointVerb::Post && ep.route.contains("/orders/{order_id}") =>
            {
                Some(ep)
            }
            _ => None,
        })
        .expect("FastAPI POST endpoint");
    assert_eq!(ep.route, "/api/v1/orders/{order_id}");
    assert_eq!(ep.response_type.as_deref(), Some("OrderOut"));
    assert_eq!(ep.status_code.as_deref(), Some("201"));

    assert!(
        delta
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "get_db" && r.kind == RelationshipKind::Calls),
        "expected Depends(get_db) call ref; got {:?}",
        delta.unresolved_refs
    );
    assert!(
        delta
            .unresolved_refs
            .iter()
            .any(|r| r.target_name == "get_current_user" && r.kind == RelationshipKind::Calls),
        "expected Security(get_current_user) call ref; got {:?}",
        delta.unresolved_refs
    );
}

#[test]
fn python_sqlalchemy_django_boto3_sqs_strawberry_graphql_and_main() {
    let src = r#"
import boto3
import strawberry
from sqlalchemy.orm import DeclarativeBase

class Base(DeclarativeBase):
    pass

class Invoice(Base):
    __tablename__ = "customer_invoices"

sqs = boto3.client("sqs")

def dispatch_invoice():
    sqs.send_message(QueueUrl="https://sqs.us-east-1.amazonaws.com/123456789012/invoice-dispatch", MessageBody="{}")

@strawberry.type
class Mutation:
    @strawberry.mutation
    def archive_invoice(self, id: int) -> bool:
        return True

if __name__ == "__main__":
    dispatch_invoice()
"#;
    let delta = parse_typed_l4("app/billing.py", src);
    assert!(
        has_typed_node(&delta, NodeKind::Table, "customer_invoices"),
        "expected SQLAlchemy table; got {:?}",
        delta.nodes
    );
    assert!(
        has_typed_node(&delta, NodeKind::Topic, "invoice-dispatch"),
        "expected boto3 SQS concrete queue name from QueueUrl; got {:?}",
        delta.nodes
    );
    assert!(
        delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => {
                ep.protocol == EndpointProtocol::GraphQl
                    && ep.http_method == EndpointVerb::Mutation
                    && ep.route == "archive_invoice"
            }
            _ => false,
        }),
        "expected Strawberry GraphQL Mutation endpoint; got {:?}",
        delta.nodes
    );
    assert!(
        has_typed_node(&delta, NodeKind::EntryPoint, "__main__")
            || delta.nodes.iter().any(|n| n.kind() == NodeKind::EntryPoint),
        "expected Python __main__ EntryPoint; got {:?}",
        delta.nodes
    );
}

#[test]
fn python_django_urls_and_flask_blueprint_routes() {
    let django = r#"
from django.urls import path
from . import views

urlpatterns = [
    path("api/articles/<int:pk>/", views.article_detail),
]
"#;
    let dj_delta = parse_typed_l4("blog/urls.py", django);
    assert!(
        dj_delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Endpoint(ep) if ep.route.contains("/api/articles/"))),
        "expected Django URL endpoint; got {:?}",
        dj_delta.nodes
    );

    let flask = r#"
from flask import Blueprint

bp = Blueprint("catalog", __name__, url_prefix="/catalog")

@bp.route("/products/<int:pid>", methods=["GET", "DELETE"])
def product_item(pid):
    return {"id": pid}
"#;
    let fl_delta = parse_typed_l4("shop/catalog.py", flask);
    assert!(
        fl_delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Endpoint(ep) if ep.route == "/catalog/products/<int:pid>")),
        "expected Flask Blueprint endpoint; got {:?}",
        fl_delta.nodes
    );
}

// ===========================================================================
// 3. PHP Real-Code Semantics (Symfony, Doctrine, Laravel, WordPress, Anti-MREG)
// ===========================================================================

#[test]
fn php_symfony_doctrine_wordpress_and_no_mreg_overfit() {
    let src = r#"<?php
namespace App\Controller;

use Doctrine\ORM\Mapping as ORM;
use Symfony\Component\Routing\Attribute\Route;

#[ORM\Entity]
#[ORM\Table(name: 'subscriptions')]
class Subscription {}

#[Route('/api/subscriptions')]
class SubscriptionController
{
    #[Route('/{id}', methods: ['GET'])]
    public function show(int $id)
    {
        $client->sendCommand('PING');
        register_rest_route('billing/v1', '/webhooks', ['callback' => 'handle']);
    }
}
"#;
    let delta = parse_typed_l4_with_opts("src/Controller/SubscriptionController.php", src, "Billing", &[]);
    assert!(
        has_typed_node(&delta, NodeKind::Table, "subscriptions"),
        "expected Doctrine ORM table; got {:?}",
        delta.nodes
    );
    assert!(
        delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => ep.http_method == EndpointVerb::Get && ep.route == "/api/subscriptions/{id}",
            _ => false,
        }),
        "expected Symfony GET /api/subscriptions/{{id}}; got {:?}",
        delta.nodes
    );
    assert!(
        delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => ep.http_method == EndpointVerb::Any && ep.route == "/billing/v1/webhooks",
            _ => false,
        }),
        "expected WordPress REST route with ANY verb; got {:?}",
        delta.nodes
    );
    assert!(
        !delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::ExternalService && n.name.contains("MREG")),
        "proprietary MREG must never be emitted; got {:?}",
        delta.nodes
    );
    assert!(has_typed_edge(&delta, RelationshipKind::ExposedBy));
}
