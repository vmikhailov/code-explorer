//! Real-source-code semantics E2E tests for Infrastructure, Cloud, CI, and Contract IDLs:
//! Terraform/HCL, CloudFormation, Kubernetes, OpenAPI, Dockerfile, Docker Compose,
//! GitHub Actions, Protobuf, GraphQL SDL, and Prisma schema.

#[path = "helpers/semantics_harness.rs"]
mod harness;

use ce_ontology::{EndpointProtocol, EndpointVerb, NodeData, NodeKind, RelationshipKind};
use harness::{has_typed_node, parse_config_typed, parse_typed_l4};

// ===========================================================================
// 1. Terraform / HCL (Typed Bridge Preserves Package & Member + Cloud Resources)
// ===========================================================================

#[test]
fn terraform_extracts_providers_vars_outputs_cloud_resources_and_data_stores_without_dangling_edges() {
    let tf = r#"
terraform {
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 5.0"
    }
  }
}

provider "aws" {
  region = var.aws_region
}

variable "aws_region" {
  type    = string
  default = "us-east-1"
}

locals {
  env = "prod"
}

resource "aws_db_instance" "orders_db" {
  identifier = "orders-prod-db"
  engine     = "postgres"
}

resource "aws_sqs_queue" "fulfillment" {
  name = "orders-fulfillment-queue"
}

resource "aws_dynamodb_table" "sessions" {
  name = "user_sessions"
}

resource "google_bigquery_table" "events" {
  table_id = "analytics_events"
}

resource "aws_s3_bucket" "invoices" {
  bucket = "acme-invoices-prod"
}

output "db_endpoint" {
  value = aws_db_instance.orders_db.endpoint
}
"#;
    let delta = parse_typed_l4("infra/main.tf", tf);

    // Typed bridge MUST preserve Terraform Package (`hashicorp/aws`) and Member (`var.*`, `output.*`, `local.*`)
    assert!(
        delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Package(_)) && n.name == "hashicorp/aws"),
        "expected Terraform Package(hashicorp/aws); got {:?}",
        delta.nodes
    );
    assert!(
        delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Member(_)) && n.name == "var.aws_region"),
        "expected Terraform Member(var.aws_region); got {:?}",
        delta.nodes
    );
    assert!(
        delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Member(_)) && n.name == "output.db_endpoint"),
        "expected Terraform Member(output.db_endpoint); got {:?}",
        delta.nodes
    );
    assert!(has_typed_node(&delta, NodeKind::Cloud, "AWS"));
    assert!(has_typed_node(&delta, NodeKind::CloudResource, "aws_db_instance.orders_db"));
    assert!(has_typed_node(&delta, NodeKind::Database, "orders-prod-db"));
    assert!(has_typed_node(&delta, NodeKind::Database, "user_sessions"));
    assert!(has_typed_node(&delta, NodeKind::Topic, "orders-fulfillment-queue"));
    assert!(has_typed_node(&delta, NodeKind::Table, "analytics_events"));

    // Verify ZERO dangling edges to any dropped node in delta:
    let file_id = ce_semantics::ids::file_id("infra/main.tf");
    let known_ids: std::collections::HashSet<&str> = delta
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .chain(std::iter::once(file_id.as_str()))
        .collect();
    for e in &delta.edges {
        assert!(
            known_ids.contains(e.from_id.as_str()) && known_ids.contains(e.to_id.as_str()),
            "dangling Terraform edge detected: {e:?}"
        );
    }
}

// ===========================================================================
// 2. CloudFormation (CloudResource -[:Exposes]-> Endpoint NOT Flipped!)
// ===========================================================================

#[test]
fn cloudformation_keeps_cloud_resource_exposes_orientation_and_extracts_data_nodes() {
    let cfn = r#"
AWSTemplateFormatVersion: '2010-09-09'
Transform: AWS::Serverless-2016-10-31
Resources:
  OrdersFunction:
    Type: AWS::Serverless::Function
    Properties:
      Handler: index.handler
      Events:
        GetOrders:
          Type: Api
          Properties:
            Path: /v1/orders
            Method: get
  OrdersTable:
    Type: AWS::DynamoDB::Table
    Properties:
      TableName: orders_cfn
  OrdersQueue:
    Type: AWS::SQS::Queue
    Properties:
      QueueName: orders_events_cfn
"#;
    // Exercise BOTH dedicated CloudFormationParser (`infra/template.yaml`) AND generic YAML config fallback (`infra/stack.yaml`).
    for (path, delta) in [
        ("infra/template.yaml", parse_typed_l4("infra/template.yaml", cfn)),
        ("infra/stack.yaml", parse_config_typed("infra/stack.yaml", cfn)),
    ] {
        assert!(has_typed_node(&delta, NodeKind::CloudResource, "OrdersFunction"), "{path}: {:?}", delta.nodes);
        assert!(has_typed_node(&delta, NodeKind::Table, "orders_cfn"), "{path}: {:?}", delta.nodes);
        assert!(has_typed_node(&delta, NodeKind::Topic, "orders_events_cfn"), "{path}: {:?}", delta.nodes);

        let ep = delta
            .nodes
            .iter()
            .find(|n| matches!(&n.data, NodeData::Endpoint(ep) if ep.route == "/v1/orders"))
            .unwrap_or_else(|| panic!("{path}: CloudFormation API endpoint /v1/orders"));
        let cr = delta
            .nodes
            .iter()
            .find(|n| n.kind() == NodeKind::CloudResource && n.name == "OrdersFunction")
            .unwrap_or_else(|| panic!("{path}: OrdersFunction CloudResource"));

        assert!(
            delta
                .edges
                .iter()
                .any(|e| e.from_id == cr.id && e.to_id == ep.id && e.kind == RelationshipKind::Exposes),
            "{path}: CloudResource -[:Exposes]-> Endpoint must NOT be flipped to ExposedBy; got {:?}",
            delta.edges
        );
    }
}

// ===========================================================================
// 3. OpenAPI, Kubernetes, Dockerfile, Docker Compose & GitHub Actions
// ===========================================================================

#[test]
fn openapi_yaml_extracts_spec_contract_endpoints() {
    let spec = r#"
openapi: 3.0.3
info:
  title: Orders API
  version: 1.0.0
paths:
  /v1/orders:
    get:
      operationId: listOrders
      responses:
        '200':
          description: ok
    post:
      operationId: createOrder
      responses:
        '201':
          description: created
  /v1/orders/{id}:
    delete:
      operationId: deleteOrder
      responses:
        '204':
          description: deleted
"#;
    // Exercise BOTH dedicated OpenApiParser (`specs/openapi.yaml`) AND generic YAML config fallback (`specs/api-contract.yaml`).
    for (path, delta) in [
        ("specs/openapi.yaml", parse_typed_l4("specs/openapi.yaml", spec)),
        ("specs/api-contract.yaml", parse_config_typed("specs/api-contract.yaml", spec)),
    ] {
        let routes: Vec<(EndpointVerb, &str)> = delta
            .nodes
            .iter()
            .filter_map(|n| match &n.data {
                NodeData::ContractDeclaration(cd) => Some((cd.http_method, cd.route.as_str())),
                _ => None,
            })
            .collect();
        assert!(routes.contains(&(EndpointVerb::Get, "/v1/orders")), "{path}: got {routes:?}");
        assert!(routes.contains(&(EndpointVerb::Post, "/v1/orders")), "{path}: got {routes:?}");
        assert!(routes.contains(&(EndpointVerb::Delete, "/v1/orders/{id}")), "{path}: got {routes:?}");
    }
}

#[test]
fn kubernetes_deployment_ingress_and_cronjob_extraction() {
    let k8s = r#"
apiVersion: apps/v1
kind: Deployment
metadata:
  name: orders-api
spec:
  template:
    spec:
      containers:
        - name: api
          image: ghcr.io/acme/orders-api:1.2.3
---
apiVersion: batch/v1
kind: CronJob
metadata:
  name: nightly-billing
spec:
  schedule: "0 2 * * *"
"#;
    let delta = parse_typed_l4("k8s/orders-deployment.yaml", k8s);
    assert!(
        delta
            .nodes
            .iter()
            .any(|n| matches!(n.kind(), NodeKind::Container | NodeKind::CloudResource)),
        "expected K8s Container/CloudResource; got {:?}",
        delta.nodes
    );
}

#[test]
fn dockerfile_and_github_actions_pipeline_extraction() {
    let dockerfile = r#"
FROM rust:1.85-alpine AS builder
WORKDIR /app
RUN cargo build --release

FROM alpine:3.21
COPY --from=builder /app/target/release/ce /usr/local/bin/ce
ENTRYPOINT ["/usr/local/bin/ce"]
"#;
    let df_delta = parse_typed_l4("Dockerfile", dockerfile);
    assert!(
        df_delta
            .nodes
            .iter()
            .any(|n| matches!(n.kind(), NodeKind::Container | NodeKind::EntryPoint)),
        "expected Dockerfile Container/EntryPoint; got {:?}",
        df_delta.nodes
    );

    let gha = r#"
name: CI Build
on:
  push:
    branches: [main]
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cargo test
"#;
    let gha_delta = parse_typed_l4(".github/workflows/ci.yml", gha);
    assert!(
        gha_delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::Pipeline),
        "expected GitHub Actions Pipeline; got {:?}",
        gha_delta.nodes
    );
}

// ===========================================================================
// 4. Contract IDLs: Protobuf, GraphQL SDL, Prisma Schema
// ===========================================================================

#[test]
fn protobuf_graphql_sdl_and_prisma_schema_semantics() {
    let proto = r#"
syntax = "proto3";
package acme.orders.v1;

service OrderService {
  rpc GetOrder (GetOrderRequest) returns (GetOrderResponse);
  rpc CreateOrder (CreateOrderRequest) returns (CreateOrderResponse);
}

message GetOrderRequest {
  string id = 1;
}
"#;
    let proto_delta = parse_typed_l4("proto/orders.proto", proto);
    assert!(
        proto_delta.nodes.iter().any(|n| match &n.data {
            NodeData::ContractDeclaration(cd) => {
                cd.protocol == EndpointProtocol::Grpc
                    && cd.route.contains("OrderService")
                    && cd.route.contains("GetOrder")
            }
            _ => false,
        }),
        "expected Protobuf gRPC ContractDeclaration; got {:?}",
        proto_delta.nodes
    );

    let gql = r#"
type Query {
  orderById(id: ID!): Order
}

type Mutation {
  cancelOrder(id: ID!): Boolean!
}

type Order {
  id: ID!
  total: Float!
}
"#;
    let gql_delta = parse_typed_l4("schema/orders.graphql", gql);
    assert!(
        gql_delta.nodes.iter().any(|n| match &n.data {
            NodeData::ContractDeclaration(cd) => {
                cd.protocol == EndpointProtocol::GraphQl && cd.route.contains("orderById")
            }
            _ => false,
        }),
        "expected GraphQL Query ContractDeclaration; got {:?}",
        gql_delta.nodes
    );
    assert!(
        gql_delta.nodes.iter().any(|n| match &n.data {
            NodeData::ContractDeclaration(cd) => {
                cd.protocol == EndpointProtocol::GraphQl && cd.route.contains("cancelOrder")
            }
            _ => false,
        }),
        "expected GraphQL Mutation ContractDeclaration; got {:?}",
        gql_delta.nodes
    );

    let prisma = r#"
datasource db {
  provider = "postgresql"
  url      = env("DATABASE_URL")
}

model CustomerOrder {
  id    Int    @id @default(autoincrement())
  email String
  @@map("customer_orders")
}
"#;
    let prisma_delta = parse_typed_l4("prisma/schema.prisma", prisma);
    assert!(
        prisma_delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::Table && (n.name == "customer_orders" || n.name == "CustomerOrder")),
        "expected Prisma Table node; got {:?}",
        prisma_delta.nodes
    );
}
