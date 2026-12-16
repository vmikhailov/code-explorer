//! Pure in-memory UAST fixture tests for `ce-parser-infra` (zero `std::fs`).

use ce_parser_infra::{
    FILE_PARSER_IDS, InfraPlatform, ansible, ci_pipeline, cloudformation, docker, helm_tpl,
    jsonnet, kubernetes, nix, openapi, pulumi, rego, reverse_proxy, serverless, starlark, systemd,
    terraform,
};
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry};
use ce_uast::SyntaxKind;

#[test]
fn infra_platform_registers_all_file_parser_ids() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&InfraPlatform);
    for &id in FILE_PARSER_IDS {
        assert!(
            reg.get_file_parser(id).is_some(),
            "missing parser registration for {id}"
        );
    }
    assert!(FILE_PARSER_IDS.contains(&reverse_proxy::ID));
    assert!(FILE_PARSER_IDS.contains(&pulumi::ID));
    assert!(FILE_PARSER_IDS.contains(&serverless::ID));
    assert!(FILE_PARSER_IDS.contains(&helm_tpl::ID));
    assert!(FILE_PARSER_IDS.contains(&jsonnet::ID));
    assert!(FILE_PARSER_IDS.contains(&systemd::ID));
    assert_eq!(FILE_PARSER_IDS.len(), 16);
}

#[test]
fn docker_multistage_and_compose_uast() {
    let df = r#"FROM rust:1.85 AS builder
RUN cargo build --release
FROM debian:bookworm-slim AS runtime
COPY --from=builder /app/ce /usr/local/bin/ce
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/ce", "serve"]
"#;
    let (arena, root) = docker::DockerParser
        .parse_to_uast(&ParseContext::new("Dockerfile.prod", df))
        .expect("dockerfile parse");
    assert_eq!(
        arena.get(root).expect("root").syntax_kind(),
        SyntaxKind::Document
    );
    assert_eq!(arena.all_types.len(), 2);
    assert_eq!(arena.all_functions.len(), 1);

    let compose = r#"services:
  api:
    image: myorg/api:latest
    ports:
      - "8080:8080"
    depends_on:
      - postgres
  postgres:
    image: postgres:16
"#;
    let (c_arena, _) = docker::DockerParser
        .parse_to_uast(&ParseContext::new("docker-compose.yml", compose))
        .expect("compose parse");
    assert_eq!(c_arena.all_types.len(), 2);
}

#[test]
fn kubernetes_multidoc_and_helm_uast() {
    let src = r#"apiVersion: apps/v1
kind: Deployment
metadata:
  name: orders-api
  namespace: prod
spec:
  template:
    spec:
      containers:
        - name: api
          image: ghcr.io/acme/orders:1.2.3
---
apiVersion: networking.k8s.io/v1
kind: Ingress
metadata:
  name: orders-ingress
spec:
  rules:
    - host: api.acme.io
      http:
        paths:
          - path: /
            backend:
              service:
                name: orders-api
"#;
    let (arena, root) = kubernetes::KubernetesParser
        .parse_to_uast(&ParseContext::new("k8s/orders.yaml", src))
        .expect("k8s parse");
    assert_eq!(
        arena.get(root).expect("root").syntax_kind(),
        SyntaxKind::Document
    );
    assert_eq!(arena.all_types.len(), 2);
    assert!(!arena.all_imports.is_empty());
}

#[test]
fn terraform_hcl2_uast() {
    let src = r#"
terraform {
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 5.0"
    }
  }
}

provider "aws" {
  region = "us-east-1"
}

resource "aws_db_instance" "orders" {
  db_name = "orders_prod"
  engine  = "postgres"
}

resource "aws_sqs_queue" "events" {
  name = "order-events"
}

module "vpc" {
  source = "./modules/vpc"
}
"#;
    let (arena, root) = terraform::TerraformParser
        .parse_to_uast(&ParseContext::new("infra/main.tf", src))
        .expect("terraform parse");
    assert_eq!(
        arena.get(root).expect("root").syntax_kind(),
        SyntaxKind::Document
    );
    assert!(arena.all_types.len() >= 4);
}

#[test]
fn cloudformation_sam_uast() {
    let src = r#"
AWSTemplateFormatVersion: '2010-09-09'
Transform: AWS::Serverless-2016-10-31
Resources:
  OrdersTable:
    Type: AWS::DynamoDB::Table
    Properties:
      TableName: orders-prod
  GetOrdersFn:
    Type: AWS::Serverless::Function
    Properties:
      Runtime: nodejs20.x
      Events:
        GetApi:
          Type: HttpApi
          Properties:
            Path: /api/orders
            Method: get
"#;
    let (arena, _) = cloudformation::CloudFormationParser
        .parse_to_uast(&ParseContext::new("infra/template.yaml", src))
        .expect("cfn parse");
    assert_eq!(arena.all_types.len(), 2);
}

#[test]
fn ansible_playbook_uast() {
    let src = r#"
- name: Deploy web tier
  hosts: webservers
  roles:
    - nginx
  tasks:
    - name: Install dependencies
      ansible.builtin.apt:
        name: curl
    - name: Run common hardening
      include_role:
        name: security-baseline
"#;
    let (arena, _) = ansible::AnsibleParser
        .parse_to_uast(&ParseContext::new("playbooks/deploy.yml", src))
        .expect("ansible parse");
    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 2);
}

#[test]
fn ci_pipeline_github_actions_uast() {
    let src = r#"name: CI
on: [push]
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cargo test --workspace
  release:
    needs: [build]
    runs-on: ubuntu-latest
    steps:
      - run: cargo build --release
"#;
    let (arena, _) = ci_pipeline::CiPipelineParser
        .parse_to_uast(&ParseContext::new(".github/workflows/ci.yml", src))
        .expect("ci parse");
    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 2);
    assert!(arena.all_imports.len() >= 2);
}

#[test]
fn openapi_yaml_uast() {
    let src = r#"openapi: 3.0.3
info:
  title: Orders API
  version: 1.0.0
paths:
  /v1/orders/{id}:
    get:
      operationId: getOrder
      responses:
        '200':
          content:
            application/json:
              schema:
                $ref: '#/components/schemas/OrderDto'
components:
  schemas:
    OrderDto:
      type: object
      properties:
        id:
          type: string
"#;
    let (arena, _) = openapi::OpenApiParser
        .parse_to_uast(&ParseContext::new("api/openapi.yaml", src))
        .expect("openapi parse");
    assert_eq!(arena.all_functions.len(), 1);
    assert_eq!(arena.all_types.len(), 1);
}

#[test]
fn nix_flake_uast() {
    let src = r#"
{
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  outputs = { self, nixpkgs }: {
    packages.x86_64-linux.default = nixpkgs.legacyPackages.x86_64-linux.mkDerivation {
      name = "demo";
    };
  };
}
"#;
    let (arena, _) = nix::NixParser
        .parse_to_uast(&ParseContext::new("flake.nix", src))
        .expect("nix parse");
    assert!(!arena.nodes.is_empty());
}

#[test]
fn rego_policy_uast() {
    let src = r#"
package authz.orders

import data.roles

default allow = false

allow {
  is_admin(input.user)
  data.roles.grants[input.user]
}

is_admin(user) {
  user == "admin"
}
"#;
    let (arena, _) = rego::RegoParser
        .parse_to_uast(&ParseContext::new("policy/authz.rego", src))
        .expect("rego parse");
    assert_eq!(arena.all_imports.len(), 1);
    assert!(arena.all_functions.len() >= 2);
}

#[test]
fn starlark_bazel_uast() {
    let src = r#"
load("@rules_rust//rust:defs.bzl", "rust_library", "rust_test")

rust_library(
    name = "orders",
    srcs = ["orders.rs"],
    deps = [":common", "//pkg/db:sqlite"],
)

rust_test(
    name = "orders_test",
    deps = [":orders"],
)
"#;
    let (arena, _) = starlark::StarlarkParser
        .parse_to_uast(&ParseContext::new("BUILD.bazel", src))
        .expect("starlark parse");
    assert_eq!(arena.all_imports.len(), 1);
    assert_eq!(arena.all_types.len(), 2);
}
