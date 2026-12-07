use super::*;
use ce_parsers_shared::{NodeKind, ParseContext, RelationshipKind};

fn build_registry() -> ParserRegistry {
    let mut reg = ParserRegistry::new();
    register_infra_parsers(&mut reg);
    reg
}

fn parse_ok(reg: &ParserRegistry, path: &str, src: &str) -> ce_parsers_shared::ParsedFile {
    reg.parse(&ParseContext::new(path, src))
        .expect("matching parser")
        .expect("parse succeeded")
}

#[test]
fn protobuf_parser_extracts_service_rpcs_endpoints_messages_enums_and_imports() {
    let src = r#"
syntax = "proto3";
package billing.v1;

import "google/protobuf/timestamp.proto";

enum InvoiceStatus {
  INVOICE_STATUS_UNSPECIFIED = 0;
  INVOICE_STATUS_PAID = 1;
}

message Invoice {
  string id = 1;
  InvoiceStatus status = 2;
  message LineItem {
    string sku = 1;
  }
}

message GetInvoiceRequest {
  string id = 1;
}

service BillingService {
  rpc GetInvoice(GetInvoiceRequest) returns (Invoice);
}
"#;
    let reg = build_registry();
    let parsed = parse_ok(&reg, "proto/billing.proto", src);

    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "BillingService"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "GetInvoice"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Endpoint && n.name == "/billing.v1.BillingService/GetInvoice"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Invoice"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "LineItem"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "InvoiceStatus"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "google/protobuf/timestamp.proto"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::UsesType && r.target_name == "GetInvoiceRequest"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::UsesType && r.target_name == "Invoice"));
}

#[test]
fn graphql_parser_extracts_schema_types_endpoints_operations_and_fragments() {
    let src = r#"
interface Node {
  id: ID!
}

type Order implements Node {
  id: ID!
  customer: Customer!
}

type Customer {
  id: ID!
  email: String!
}

input CreateOrderInput {
  customerId: ID!
}

enum OrderStatus {
  PENDING
  SHIPPED
}

type Query {
  order(id: ID!): Order
}

type Mutation {
  createOrder(input: CreateOrderInput!): Order
}

query GetOrder($id: ID!) {
  order(id: $id) {
    ...OrderFields
  }
}

fragment OrderFields on Order {
  id
}
"#;
    let reg = build_registry();
    let parsed = parse_ok(&reg, "schema/orders.graphql", src);

    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Order"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Node"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "CreateOrderInput"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderStatus"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "Query.order"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Endpoint && n.name == "Mutation.createOrder"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "GetOrder"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "OrderFields"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::InheritsFrom && r.target_name == "Node"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "Query.order"));
}

#[test]
fn nix_parser_extracts_flake_inputs_outputs_imports_and_builders() {
    let src = r#"
{
  description = "Service flake";
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-24.11";
    flake-utils.url = "github:numtide/flake-utils";
  };
  outputs = { self, nixpkgs, flake-utils }: {
    packages.default = pkgs.buildRustPackage {
      pname = "ce";
      src = ./.;
    };
    nixosConfigurations.prod = {
      imports = [ ./hardware.nix ./networking.nix ];
    };
  };
}
"#;
    let reg = build_registry();
    let parsed = parse_ok(&reg, "flake.nix", src);

    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Package && n.name == "nixpkgs"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Package && n.name == "flake-utils"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Module && n.name == "default"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "./hardware.nix"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "buildRustPackage"));
}

#[test]
fn cmake_parser_extracts_project_targets_links_packages_and_functions() {
    let src = r#"
cmake_minimum_required(VERSION 3.24)
project(OrderEngine)

find_package(OpenSSL REQUIRED)
add_subdirectory(third_party/fmt)

add_library(engine_core STATIC src/core.cpp src/core.hpp)
add_executable(engine_cli src/main.cpp)
target_link_libraries(engine_cli PRIVATE engine_core OpenSSL::SSL)

function(configure_warnings target)
  target_compile_options(${target} PRIVATE -Wall)
endfunction()
"#;
    let reg = build_registry();
    let parsed = parse_ok(&reg, "CMakeLists.txt", src);

    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Module && n.name == "OrderEngine"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Module && n.name == "engine_core"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Module && n.name == "engine_cli"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Package && n.name == "OpenSSL"));
    assert!(parsed
        .nodes
        .iter()
        .any(|n| n.kind == NodeKind::Function && n.name == "configure_warnings"));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::DependsOn && e.from_id.ends_with(":engine_cli") && e.to_id.ends_with(":engine_core")));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "OpenSSL::SSL"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "third_party/fmt"));
}

#[test]
fn make_parser_extracts_targets_phony_prereqs_variables_and_includes() {
    let src = r#"
include common.mk

CC := gcc
CFLAGS = -O2

.PHONY: all build test

all: build test

build: src/main.c
	$(CC) $(CFLAGS) -o app src/main.c

test: build
	./app --test
"#;
    let reg = build_registry();
    let parsed = parse_ok(&reg, "Makefile", src);

    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "all"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "build"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "test"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "CC"));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::DependsOn && e.from_id.ends_with(":all") && e.to_id.ends_with(":build")));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "common.mk"));
}

#[test]
fn starlark_parser_extracts_loads_targets_deps_bazel_dep_and_functions() {
    let src = r#"
load("@rules_rust//rust:defs.bzl", "rust_library", "rust_binary", "rust_test")

bazel_dep(name = "rules_rust", version = "0.54.0")

def helper_macro(name):
    return name

rust_library(
    name = "core_lib",
    srcs = ["src/lib.rs"],
)

rust_binary(
    name = "server_bin",
    srcs = ["src/main.rs"],
    deps = [
        ":core_lib",
        "//crates/shared:shared_lib",
    ],
)

rust_test(
    name = "server_test",
    deps = [":server_bin"],
)
"#;
    let reg = build_registry();
    let parsed = parse_ok(&reg, "services/api/BUILD.bazel", src);

    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Package && n.name == "rules_rust"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "helper_macro"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Module && n.name == "core_lib"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Module && n.name == "server_bin"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::TestSuite && n.name == "server_test"));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::DependsOn && e.from_id.ends_with(":server_bin") && e.to_id.ends_with(":core_lib")));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "@rules_rust//rust:defs.bzl"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "//crates/shared:shared_lib"));
}

#[test]
fn rego_parser_extracts_package_imports_policy_rules_functions_and_tests() {
    let src = r#"
package authz.orders

import rego.v1
import data.authz.roles

default allow := false

allow if {
    is_admin(input.user)
    data.authz.roles.can_write
}

is_admin(user) if {
    user.role == "admin"
}

test_allow_admin if {
    allow with input as {"user": {"role": "admin"}}
}
"#;
    let reg = build_registry();
    let parsed = parse_ok(&reg, "policies/orders.rego", src);

    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Policy && n.name == "authz.orders"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Policy && n.name == "allow"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "is_admin"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Test && n.name == "test_allow_admin"));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "data.authz.roles"));
    assert!(
        parsed
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::Calls && r.target_name == "is_admin"),
        "expected Calls is_admin, got: {:?}",
        parsed.unresolved_refs
    );
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::References && r.target_name == "data.authz.roles.can_write"));
}

#[test]
fn bicep_parser_extracts_azure_resources_semantic_stores_modules_and_depends_on() {
    let src = r#"
param location string = 'westeurope'
var prefix = 'prod'

type EnvConfig = {
  tier: string
}

func makeName(base string) string => '${prefix}-${base}'

resource pgServer 'Microsoft.DBforPostgreSQL/flexibleServers@2023-03-01-preview' = {
  name: makeName('pg')
  location: location
}

resource ordersTopic 'Microsoft.ServiceBus/namespaces/topics@2022-10-01-preview' = {
  name: makeName('orders')
  dependsOn: [
    pgServer
  ]
}

module network './modules/vnet.bicep' = {
  name: 'vnet-deploy'
}

output serverId string = pgServer.id
"#;
    let reg = build_registry();
    let parsed = parse_ok(&reg, "infra/main.bicep", src);

    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Cloud && n.name == "Azure"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::CloudResource && n.name == "pgServer"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "pgServer"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::CloudResource && n.name == "ordersTopic"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "ordersTopic"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Module && n.name == "network"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Member && n.name == "location"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "EnvConfig"));
    assert!(parsed.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "makeName"));
    assert!(parsed
        .edges
        .iter()
        .any(|e| e.kind == RelationshipKind::DependsOn && e.from_id.ends_with(":ordersTopic") && e.to_id.ends_with(":pgServer")));
    assert!(parsed
        .unresolved_refs
        .iter()
        .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "./modules/vnet.bicep"));
}
