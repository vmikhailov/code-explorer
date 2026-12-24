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

// ===========================================================================
// 5. Section 1 High-Value Parsers: Properties/INI, Avro, Jupyter,
//    Reverse Proxies (Nginx/HAProxy/Envoy/Traefik), CI/CD & GitOps
// ===========================================================================

#[test]
fn properties_and_ini_extract_config_databases_and_caches() {
    let props = r#"
# Spring Boot datasource & Redis config
spring.datasource.url=jdbc:postgresql://pg.internal:5432/orders_db
spring.redis.host=redis.internal
app.billing.endpoint=https://billing.internal/v1/charge
"#;
    let props_delta = parse_config_typed("src/main/resources/application.properties", props);
    assert!(
        props_delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::Database),
        "expected Database node from application.properties; got {:?}",
        props_delta.nodes
    );

    let ini = r#"
[database]
sqlalchemy.url = postgres://user:pass@db.internal:5432/analytics

[cache]
redis_url = redis://cache.internal:6379/0
"#;
    let ini_delta = parse_config_typed("config/settings.ini", ini);
    assert!(
        ini_delta
            .nodes
            .iter()
            .any(|n| matches!(n.kind(), NodeKind::Database | NodeKind::Cache)),
        "expected Database/Cache node from settings.ini; got {:?}",
        ini_delta.nodes
    );
}

#[test]
fn avro_schema_and_idl_extract_contract_declarations_and_types() {
    let avsc = r#"{
  "type": "record",
  "namespace": "com.acme.orders",
  "name": "OrderCreated",
  "fields": [
    { "name": "orderId", "type": "string" },
    { "name": "customer", "type": "CustomerRef" }
  ]
}"#;
    let avsc_delta = parse_typed_l4("schemas/order_created.avsc", avsc);
    assert!(
        avsc_delta.nodes.iter().any(|n| match &n.data {
            NodeData::ContractDeclaration(cd) => {
                cd.spec_format.as_deref() == Some("avro") && n.name.contains("OrderCreated")
            }
            _ => false,
        }),
        "expected Avro ContractDeclaration for OrderCreated; got {:?}",
        avsc_delta.nodes
    );

    let avdl = r#"
@namespace("com.acme.billing")
protocol BillingProtocol {
  record Invoice {
    string id;
    long amountCents;
  }
  Invoice getInvoice(string id);
}
"#;
    let avdl_delta = parse_typed_l4("schemas/billing.avdl", avdl);
    assert!(
        avdl_delta.nodes.iter().any(|n| match &n.data {
            NodeData::ContractDeclaration(cd) => {
                cd.protocol == EndpointProtocol::Rpc
                    && cd.spec_format.as_deref() == Some("avro")
                    && cd.route.contains("BillingProtocol")
                    && cd.route.contains("getInvoice")
            }
            _ => false,
        }),
        "expected Avro IDL RPC ContractDeclaration; got {:?}",
        avdl_delta.nodes
    );
}

#[test]
fn jupyter_notebook_splices_python_and_sql_magic_cells_through_l4_semantics() {
    let ipynb = r##"{
  "metadata": { "kernelspec": { "language": "python" } },
  "cells": [
    {
      "cell_type": "markdown",
      "source": ["# Daily Orders ETL"]
    },
    {
      "cell_type": "code",
      "source": [
        "%matplotlib inline\n",
        "import requests\n",
        "def fetch_rates():\n",
        "    return requests.get('https://fx.internal/v1/rates')\n"
      ]
    },
    {
      "cell_type": "code",
      "source": [
        "%%sql\n",
        "SELECT o.id, c.email FROM raw_orders o JOIN customers c ON o.cid = c.id;\n"
      ]
    }
  ]
}"##;
    let pf = harness::parse_full("notebooks/orders_etl.ipynb", ipynb);
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "fetch_rates"),
        "expected spliced Python Function fetch_rates; got {:?}",
        pf.nodes
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("fx.internal")),
        "expected Python L4 ExternalService from notebook; got {:?}",
        pf.nodes
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name.eq_ignore_ascii_case("raw_orders")),
        "expected SQL Table raw_orders from %%sql cell; got {:?}",
        pf.nodes
    );
}

#[test]
fn reverse_proxies_extract_ingress_routes_and_upstream_service_calls() {
    let nginx = r#"
upstream orders_api {
    server orders-svc:8080;
}
server {
    listen 443 ssl;
    server_name api.acme.com;
    location /api/orders {
        proxy_pass http://orders_api;
    }
    location /acme.Billing/ {
        grpc_pass grpc://billing-svc:9090;
    }
}
"#;
    let nginx_delta = parse_typed_l4("deploy/nginx/nginx.conf", nginx);
    assert!(
        nginx_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Ingress(ep) => {
                ep.framework.as_deref() == Some("nginx") && ep.route == "/api/orders"
            }
            _ => false,
        }),
        "expected Nginx Ingress /api/orders; got {:?}",
        nginx_delta.nodes
    );
    assert!(
        nginx_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Ingress(ep) => ep.protocol == EndpointProtocol::Grpc,
            _ => false,
        }),
        "expected Nginx gRPC Ingress; got {:?}",
        nginx_delta.nodes
    );
    assert!(
        !nginx_delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::ExternalService),
        "internal nginx upstream aliases must NOT emit phantom ExternalService nodes; got {:?}",
        nginx_delta.nodes
    );
    assert!(
        nginx_delta.unresolved_refs.iter().any(|u| {
            u.kind == RelationshipKind::Exposes && u.target_name == "orders-svc"
        }),
        "expected internal upstream Exposes ref to orders-svc; got {:?}",
        nginx_delta.unresolved_refs
    );
    assert!(
        nginx_delta.unresolved_refs.iter().any(|u| {
            u.kind == RelationshipKind::Exposes && u.target_name == "billing-svc"
        }),
        "expected internal upstream Exposes ref to billing-svc; got {:?}",
        nginx_delta.unresolved_refs
    );

    let haproxy = r#"
frontend web_in
    bind *:80
    acl is_auth path_beg /auth
    use_backend auth_be if is_auth
backend auth_be
    server auth1 auth-svc:4000
"#;
    let ha_delta = parse_typed_l4("infra/haproxy.cfg", haproxy);
    assert!(
        ha_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Ingress(ep) => {
                ep.framework.as_deref() == Some("haproxy") && ep.route == "/auth"
            }
            _ => false,
        }),
        "expected HAProxy Ingress /auth; got {:?}",
        ha_delta.nodes
    );
    assert!(
        !ha_delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::ExternalService),
        "internal HAProxy upstream must NOT emit phantom ExternalService; got {:?}",
        ha_delta.nodes
    );
    assert!(
        ha_delta.unresolved_refs.iter().any(|u| {
            u.kind == RelationshipKind::Exposes && u.target_name == "auth-svc"
        }),
        "expected HAProxy upstream Exposes ref to auth-svc; got {:?}",
        ha_delta.unresolved_refs
    );

    let envoy = r#"
static_resources:
  listeners:
    - name: http_edge
      address:
        socket_address: { address: 0.0.0.0, port_value: 8080 }
      filter_chains:
        - filters:
            - name: envoy.filters.network.http_connection_manager
              typed_config:
                route_config:
                  virtual_hosts:
                    - name: api
                      domains: ["edge.acme.io"]
                      routes:
                        - match: { prefix: "/v2/catalog" }
                          route: { cluster: catalog_cluster }
  clusters:
    - name: catalog_cluster
      load_assignment:
        endpoints:
          - lb_endpoints:
              - endpoint:
                  address:
                    socket_address: { address: catalog-svc, port_value: 5000 }
"#;
    let envoy_delta = parse_typed_l4("deploy/envoy.yaml", envoy);
    assert!(
        envoy_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Ingress(ep) => {
                ep.framework.as_deref() == Some("envoy") && ep.route == "/v2/catalog"
            }
            _ => false,
        }),
        "expected Envoy Ingress /v2/catalog; got {:?}",
        envoy_delta.nodes
    );
    assert!(
        !envoy_delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::ExternalService),
        "internal Envoy upstream must NOT emit phantom ExternalService; got {:?}",
        envoy_delta.nodes
    );
    assert!(
        envoy_delta.unresolved_refs.iter().any(|u| {
            u.kind == RelationshipKind::Exposes && u.target_name == "catalog-svc"
        }),
        "expected Envoy upstream Exposes ref to catalog-svc; got {:?}",
        envoy_delta.unresolved_refs
    );

    let traefik = r#"
[http.routers.orders]
  rule = "Host(`shop.acme.io`) && PathPrefix(`/orders`)"
  service = "orders-svc"
[http.services.orders-svc.loadBalancer]
  [[http.services.orders-svc.loadBalancer.servers]]
    url = "http://orders-backend:8080"
"#;
    let tr_delta = parse_typed_l4("proxy/traefik.toml", traefik);
    assert!(
        tr_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Ingress(ep) => {
                ep.framework.as_deref() == Some("traefik") && ep.route == "/orders"
            }
            _ => false,
        }),
        "expected Traefik Ingress /orders; got {:?}",
        tr_delta.nodes
    );
    assert!(
        !tr_delta
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::ExternalService),
        "internal Traefik upstream must NOT emit phantom ExternalService; got {:?}",
        tr_delta.nodes
    );
    assert!(
        tr_delta.unresolved_refs.iter().any(|u| {
            u.kind == RelationshipKind::Exposes && u.target_name == "orders-backend"
        }),
        "expected Traefik upstream Exposes ref to orders-backend; got {:?}",
        tr_delta.unresolved_refs
    );
}

#[test]
fn cicd_and_gitops_extract_jenkins_bitbucket_actions_argo_workflows_and_argocd() {
    let jenkinsfile = r#"
pipeline {
    agent any
    stages {
        stage('Build') {
            steps { sh 'mvn package' }
        }
        stage('Deploy') {
            steps { sh './deploy.sh' }
        }
    }
}
"#;
    let jf_delta = parse_typed_l4("Jenkinsfile", jenkinsfile);
    assert!(
        jf_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Pipeline(p) => p.provider.as_deref() == Some("jenkins") && n.name == "Build",
            _ => false,
        }),
        "expected Jenkinsfile Pipeline(Build); got {:?}",
        jf_delta.nodes
    );
    assert!(
        jf_delta
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::DependsOn),
        "expected Jenkinsfile stage DEPENDS_ON edge; got {:?}",
        jf_delta.edges
    );

    let bitbucket = r#"
image: rust:1.85
pipelines:
  default:
    - step:
        name: Check
        script: [cargo check]
    - step:
        name: Release
        script: [cargo build --release]
"#;
    let bb_delta = parse_typed_l4("bitbucket-pipelines.yml", bitbucket);
    assert!(
        bb_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Pipeline(p) => {
                p.provider.as_deref() == Some("bitbucket_pipelines") && n.name == "Release"
            }
            _ => false,
        }),
        "expected Bitbucket Pipeline(Release); got {:?}",
        bb_delta.nodes
    );
    assert!(
        bb_delta
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::DependsOn),
        "expected Bitbucket step DEPENDS_ON edge"
    );

    let action = r#"
name: Build Binary
runs:
  using: composite
  steps:
    - id: setup
      uses: dtolnay/rust-toolchain@stable
    - id: compile
      run: cargo build
"#;
    let act_delta = parse_typed_l4(".github/actions/build/action.yml", action);
    assert!(
        act_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Pipeline(p) => {
                p.provider.as_deref() == Some("github_actions") && n.name == "compile"
            }
            _ => false,
        }),
        "expected GitHub composite action Pipeline(compile); got {:?}",
        act_delta.nodes
    );

    let argo_wf = r#"
apiVersion: argoproj.io/v1alpha1
kind: Workflow
metadata:
  name: nightly-sync
spec:
  templates:
    - name: main
      dag:
        tasks:
          - name: extract
            template: worker
          - name: load
            template: worker
            dependencies: [extract]
    - name: worker
      container:
        image: acme/sync:1.0
"#;
    let wf_delta = parse_typed_l4("workflows/nightly-sync.yaml", argo_wf);
    assert!(
        wf_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Pipeline(p) => {
                p.provider.as_deref() == Some("argo_workflows") && n.name == "load"
            }
            _ => false,
        }),
        "expected Argo Workflow Pipeline(load); got {:?}",
        wf_delta.nodes
    );
    assert!(
        wf_delta
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::DependsOn),
        "expected Argo Workflow DAG DEPENDS_ON edge"
    );

    let argocd_app = r#"
apiVersion: argoproj.io/v1alpha1
kind: Application
metadata:
  name: orders-prod
spec:
  source:
    repoURL: https://github.com/acme/orders.git
    path: deploy/prod
  destination:
    namespace: orders
"#;
    let cd_delta = parse_typed_l4("argocd/apps/orders.yaml", argocd_app);
    assert!(
        cd_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Pipeline(p) => {
                p.provider.as_deref() == Some("argocd") && n.name == "orders-prod"
            }
            _ => false,
        }),
        "expected ArgoCD Application Pipeline(orders-prod); got {:?}",
        cd_delta.nodes
    );
    assert!(
        cd_delta
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::Deploys && r.target_name == "deploy/prod"),
        "expected ArgoCD Deploys unresolved ref; got {:?}",
        cd_delta.unresolved_refs
    );
}
