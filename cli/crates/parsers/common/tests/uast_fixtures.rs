//! Pure in-memory UAST fixture tests for `ce-parser-common` (zero `std::fs`).

use ce_parser_common::{
    CommonPlatform, FILE_PARSER_IDS, avro, cypher, dotenv, gherkin, graphql, http_file, json,
    jupyter, kql, make, prisma, properties, proto, shell, sql, thrift, wsdl,
};
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry};
use ce_uast::NodePayload;

#[test]
fn common_platform_registers_all_file_parser_ids() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    for &id in FILE_PARSER_IDS {
        assert!(
            reg.get_file_parser(id).is_some(),
            "missing parser registration for {id}"
        );
    }
    assert!(FILE_PARSER_IDS.contains(&dotenv::ID));
    assert!(FILE_PARSER_IDS.contains(&properties::ID));
    assert!(FILE_PARSER_IDS.contains(&avro::ID));
    assert!(FILE_PARSER_IDS.contains(&jupyter::ID));
    assert!(FILE_PARSER_IDS.contains(&cypher::ID));
    assert!(FILE_PARSER_IDS.contains(&gherkin::ID));
    assert!(FILE_PARSER_IDS.contains(&http_file::ID));
    assert!(FILE_PARSER_IDS.contains(&kql::ID));
    assert!(FILE_PARSER_IDS.contains(&wsdl::ID));
    assert_eq!(FILE_PARSER_IDS.len(), 26);
}

#[test]
fn dotenv_uast_extracts_key_values() {
    let src = r#"
# Database config
DATABASE_URL=postgres://localhost:5432/app
export API_KEY="secret-value"
"#;
    let ctx = ParseContext::new(".env.local", src);
    let (arena, root) = dotenv::DotEnvParser.parse_to_uast(&ctx).expect("dotenv parse");
    assert_eq!(arena.root, Some(root));
    let kvs: Vec<(&str, &str)> = match &arena.get(root).expect("root").payload {
        NodePayload::Document { children } => arena
            .children_of(*children)
            .iter()
            .filter_map(|&id| match &arena.get(id)?.payload {
                NodePayload::KeyValueExpression { key, value } => {
                    let k = arena.slice_trimmed(*key, src);
                    let v = value.and_then(|vid| match &arena.get(vid)?.payload {
                        NodePayload::LiteralExpression { value, .. } => {
                            Some(arena.slice_trimmed(*value, src))
                        }
                        _ => None,
                    })?;
                    Some((k, v))
                }
                _ => None,
            })
            .collect(),
        _ => panic!("expected Document"),
    };
    assert_eq!(
        kvs,
        vec![
            ("DATABASE_URL", "postgres://localhost:5432/app"),
            ("API_KEY", "\"secret-value\""),
        ]
    );
}

#[test]
fn make_uast_extracts_targets_phony_vars_and_includes() {
    let src = r#"
include common.mk
CC := gcc

.PHONY: all clean

all: build test
	@echo done

build:
	$(CC) main.c -o app

clean:
	rm -f app
"#;
    let ctx = ParseContext::new("Makefile", src);
    let (arena, root) = make::MakeParser.parse_to_uast(&ctx).expect("make parse");
    assert_eq!(arena.root, Some(root));
    assert!(
        arena
            .all_imports
            .iter()
            .any(|&id| match arena.get(id).map(|n| &n.payload) {
                Some(NodePayload::ImportDeclaration { source, .. }) =>
                    arena.slice_trimmed(*source, src) == "common.mk",
                _ => false,
            })
    );
    let fns: Vec<&str> = arena
        .all_functions
        .iter()
        .filter_map(|&id| match &arena.get(id)?.payload {
            NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_trimmed(*name, src)),
            _ => None,
        })
        .collect();
    assert!(fns.contains(&"all"));
    assert!(fns.contains(&"build"));
    assert!(fns.contains(&"clean"));
}

#[test]
fn proto_uast_extracts_package_service_rpc_message_enum() {
    let src = r#"
syntax = "proto3";
package orders.v1;

import "google/protobuf/timestamp.proto";

enum Status {
  UNKNOWN = 0;
  PAID = 1;
}

message Order {
  string id = 1;
  Status status = 2;
}

service OrderService {
  rpc GetOrder (Order) returns (Order);
}
"#;
    let ctx = ParseContext::new("proto/orders.proto", src);
    let (arena, _root) = proto::ProtoParser.parse_to_uast(&ctx).expect("proto parse");
    assert!(arena.all_imports.len() == 1);
    assert!(arena.all_types.len() >= 3);
    assert!(arena.all_functions.len() == 1);
}

#[test]
fn graphql_uast_extracts_types_resolvers_and_operations() {
    let src = r#"
interface Node {
  id: ID!
}

type User implements Node {
  id: ID!
  name: String!
}

type Query {
  user(id: ID!): User
}

query GetUser {
  user
}
"#;
    let ctx = ParseContext::new("schema.graphql", src);
    let (arena, _root) = graphql::GraphqlParser
        .parse_to_uast(&ctx)
        .expect("graphql parse");
    assert!(arena.all_types.len() >= 3);
    assert!(arena.all_functions.len() >= 2);
}

#[test]
fn thrift_uast_extracts_service_struct_and_include() {
    let src = r#"
include "shared.thrift"

struct Order {
  1: string id,
  2: i64 total
}

service OrderService {
  Order getOrder(1: string id),
  void cancelOrder(1: string id)
}
"#;
    let ctx = ParseContext::new("idl/orders.thrift", src);
    let (arena, _root) = thrift::ThriftParser
        .parse_to_uast(&ctx)
        .expect("thrift parse");
    assert_eq!(arena.all_imports.len(), 1);
    assert!(arena.all_types.len() >= 2);
    assert_eq!(arena.all_functions.len(), 2);
}

#[test]
fn prisma_uast_extracts_datasource_models_and_enums() {
    let src = r#"
datasource db {
  provider = "postgresql"
  url      = env("DATABASE_URL")
}

enum Role {
  USER
  ADMIN
}

model User {
  id    Int    @id
  email String @unique
  role  Role
  @@map("users")
}

model Order {
  id     Int  @id
  userId Int
  user   User @relation(fields: [userId], references: [id])
}
"#;
    let ctx = ParseContext::new("prisma/schema.prisma", src);
    let (arena, _root) = prisma::PrismaParser
        .parse_to_uast(&ctx)
        .expect("prisma parse");
    assert_eq!(arena.all_types.len(), 4);
}

#[test]
fn shell_uast_extracts_bash_powershell_and_batch() {
    let bash_src = r#"
source ./env.sh
deploy() {
  curl -X POST https://api.example.com/deploy
  psql -c "SELECT * FROM users"
}
"#;
    let (b_arena, _) = shell::ShellParser
        .parse_to_uast(&ParseContext::new("scripts/deploy.sh", bash_src))
        .expect("bash parse");
    assert_eq!(b_arena.all_imports.len(), 1);
    assert_eq!(b_arena.all_functions.len(), 1);
    assert!(b_arena.all_calls.len() >= 2);

    let ps_src = r#"
Import-Module Az.Accounts
function Sync-Data {
  Invoke-RestMethod -Method GET https://api.example.com/items
}
"#;
    let (p_arena, _) = shell::ShellParser
        .parse_to_uast(&ParseContext::new("scripts/sync.ps1", ps_src))
        .expect("ps parse");
    assert_eq!(p_arena.all_imports.len(), 1);
    assert_eq!(p_arena.all_functions.len(), 1);
    assert!(!p_arena.all_calls.is_empty());

    let bat_src = r#"
@echo off
call setup.bat
:build
dotnet build
"#;
    let (w_arena, _) = shell::ShellParser
        .parse_to_uast(&ParseContext::new("scripts/build.bat", bat_src))
        .expect("batch parse");
    assert_eq!(w_arena.all_imports.len(), 1);
    assert_eq!(w_arena.all_functions.len(), 1);
    assert!(!w_arena.all_calls.is_empty());
}

#[test]
fn extended_json5_bats_and_sql_variants_resolve_and_parse() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);

    assert_eq!(
        reg.get_for_path("renovate.json5").map(|p| p.id()),
        Some(json::ID)
    );
    assert_eq!(
        reg.get_for_path("test/suite.bats").map(|p| p.id()),
        Some(shell::ID)
    );
    for sql_path in ["db/Player.sq", "queries/agg.pgsql", "queries/agg.mysql"] {
        assert_eq!(
            reg.get_for_path(sql_path).map(|p| p.id()),
            Some(sql::ID),
            "expected SqlParser for {sql_path}"
        );
    }

    let (sq_arena, _) = sql::SqlParser
        .parse_to_uast(&ParseContext::new(
            "Player.sq",
            "CREATE TABLE player (id INTEGER PRIMARY KEY);\nSELECT * FROM player;\n",
        ))
        .expect("parse .sq");
    assert!(sq_arena.nodes.iter().any(|n| matches!(n.payload, NodePayload::SqlStatement { .. })));

    let (bats_arena, _) = shell::ShellParser
        .parse_to_uast(&ParseContext::new(
            "test/cli.bats",
            "#!/usr/bin/env bats\nsetup() {\n  mkdir -p /tmp/x\n}\n",
        ))
        .expect("parse .bats");
    assert_eq!(bats_arena.all_functions.len(), 1);
}
