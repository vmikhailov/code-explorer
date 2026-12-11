//! Real-source-code semantics E2E tests covering ALL remaining language bundles
//! (`fsharp`, `vbnet`, `scala`, `groovy`, `clojure`, `android_xml`, `vue`, `svelte`, `astro`,
//! `elixir`, `erlang`, `swift`, `objc`, `dart`, `zig`, `haskell`, `ocaml`, `lua`, `abap`,
//! `cobol`, `bicep`, `ansible`, `nix`, `rego`, `starlark`, `shell`, `make`)
//! PLUS cross-cutting resilience (empty files, malformed syntax, multi-byte UTF-8, and
//! cross-language test-file suppression).

#[path = "helpers/semantics_harness.rs"]
mod harness;

use ce_ontology::{EndpointVerb, NodeData, NodeKind, RelationshipKind};
use harness::{has_typed_edge, has_typed_node, parse_full, parse_typed_l4};

// ===========================================================================
// 1. .NET Siblings (F#, VB.NET) & JVM Siblings (Scala, Groovy, Clojure, Android XML)
// ===========================================================================

#[test]
fn fsharp_and_vbnet_real_code_semantics() {
    let fs_src = r#"
module OrdersApp

open Giraffe

let webApp =
    choose [
        GET >=> route "/api/orders" >=> text "ok"
    ]

[<EntryPoint>]
let main argv =
    0
"#;
    let fs_pf = parse_full("src/Program.fs", fs_src);
    assert!(
        fs_pf
            .nodes
            .iter()
            .any(|n| matches!(n.kind, NodeKind::EntryPoint | NodeKind::Function)),
        "F# nodes: {:?}",
        fs_pf.nodes
    );

    let vb_src = r#"
Imports System
Namespace Acme.Billing
    Public Class InvoiceService
        Public Function CalculateTotal(amount As Decimal) As Decimal
            Return amount
        End Function
    End Class
End Namespace
"#;
    let vb_pf = parse_full("src/InvoiceService.vb", vb_src);
    assert!(
        vb_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "InvoiceService"),
        "VB.NET nodes: {:?}",
        vb_pf.nodes
    );
}

#[test]
fn scala_groovy_clojure_and_android_manifest_xml_semantics() {
    let scala_src = r#"
package com.acme.orders

class OrderController {
  def getOrder(id: String): String = {
    val url = "https://api.payments.acme.io/v1/orders"
    url
  }
}
"#;
    let scala_pf = parse_full("src/main/scala/OrderController.scala", scala_src);
    assert!(
        scala_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "OrderController"),
        "Scala nodes: {:?}",
        scala_pf.nodes
    );

    let groovy_src = r#"
package com.acme

class BillingJob {
    void execute() {
        println "running"
    }
}
"#;
    let groovy_pf = parse_full("src/main/groovy/BillingJob.groovy", groovy_src);
    assert!(
        groovy_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "BillingJob"),
        "Groovy nodes: {:?}",
        groovy_pf.nodes
    );

    let clj_src = r#"
(ns acme.orders
  (:require [compojure.core :refer [defroutes GET POST]]))

(defn handle-order [req]
  {:status 200})
"#;
    let clj_pf = parse_full("src/acme/orders.clj", clj_src);
    assert!(
        clj_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "handle-order"),
        "Clojure nodes: {:?}",
        clj_pf.nodes
    );

    let manifest = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.acme.shop">
  <application android:label="Shop">
    <activity android:name=".MainActivity" android:exported="true">
      <intent-filter>
        <action android:name="android.intent.action.MAIN" />
        <category android:name="android.intent.category.LAUNCHER" />
      </intent-filter>
    </activity>
    <service android:name=".SyncService" />
  </application>
</manifest>
"#;
    let android_delta = parse_typed_l4("app/src/main/AndroidManifest.xml", manifest);
    assert!(
        has_typed_node(&android_delta, NodeKind::EntryPoint, "MainActivity"),
        "AndroidManifest.xml should emit MainActivity EntryPoint; got {:?}",
        android_delta.nodes
    );
    assert!(
        android_delta.nodes.iter().any(|n| match &n.data {
            NodeData::EntryPoint(ep) => n.name.contains("MainActivity") && ep.is_launcher,
            _ => false,
        }),
        "MainActivity EntryPoint must be marked is_launcher=true; got {:?}",
        android_delta.nodes
    );
}

// ===========================================================================
// 2. Frontend SFCs (Vue, Svelte, Astro)
// ===========================================================================

#[test]
fn vue_svelte_and_astro_sfc_semantics() {
    let vue_src = r#"<template><div>{{ orderId }}</div></template>
<script setup lang="ts">
const loadOrder = async () => {
  await fetch('https://api.storefront.acme.io/v1/orders');
};
</script>
"#;
    let vue_delta = parse_typed_l4("src/components/OrderView.vue", vue_src);
    assert!(
        has_typed_node(&vue_delta, NodeKind::ExternalService, "api.storefront.acme.io"),
        "Vue SFC fetch() should emit ExternalService; got {:?}",
        vue_delta.nodes
    );

    let svelte_src = r#"<script lang="ts">
async function refresh() {
  await fetch('https://api.svelte.acme.io/v1/feed');
}
</script>
<button on:click={refresh}>Refresh</button>
"#;
    let svelte_delta = parse_typed_l4("src/routes/Feed.svelte", svelte_src);
    assert!(
        has_typed_node(&svelte_delta, NodeKind::ExternalService, "api.svelte.acme.io"),
        "Svelte SFC fetch() should emit ExternalService; got {:?}",
        svelte_delta.nodes
    );

    let astro_src = r#"---
const resp = await fetch('https://cms.acme.io/v1/posts');
const posts = await resp.json();
---
<ul>{posts.map((p) => <li>{p.title}</li>)}</ul>
"#;
    let astro_delta = parse_typed_l4("src/pages/blog.astro", astro_src);
    assert!(
        has_typed_node(&astro_delta, NodeKind::ExternalService, "cms.acme.io"),
        "Astro frontmatter fetch() should emit ExternalService; got {:?}",
        astro_delta.nodes
    );
}

// ===========================================================================
// 3. BEAM (Elixir Phoenix/Ecto, Erlang), Apple (Swift Vapor, ObjC main)
// ===========================================================================

#[test]
fn elixir_phoenix_routes_ecto_schema_and_erlang_semantics() {
    let ex_src = r#"
defmodule AcmeWeb.Router do
  use AcmeWeb, :router

  scope "/api/v1", AcmeWeb do
    get "/orders/:id", OrderController, :show
    post "/orders", OrderController, :create
  end
end

defmodule Acme.Orders.Order do
  use Ecto.Schema

  schema "sales_orders" do
    field :total, :integer
  end
end
"#;
    let ex_delta = parse_typed_l4("lib/acme_web/router.ex", ex_src);
    let routes: Vec<(EndpointVerb, &str)> = ex_delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((ep.http_method, ep.route.as_str())),
            _ => None,
        })
        .collect();
    assert!(routes.contains(&(EndpointVerb::Get, "/api/v1/orders/:id")), "got {routes:?}");
    assert!(routes.contains(&(EndpointVerb::Post, "/api/v1/orders")), "got {routes:?}");
    assert!(
        has_typed_node(&ex_delta, NodeKind::Table, "sales_orders"),
        "expected Ecto Table(sales_orders); got {:?}",
        ex_delta.nodes
    );

    let erl_src = r#"
-module(orders_worker).
-export([start_link/0, handle_call/3]).

start_link() ->
    ok.

handle_call(_Req, _From, State) ->
    {reply, ok, State}.
"#;
    let erl_pf = parse_full("src/orders_worker.erl", erl_src);
    assert!(
        erl_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "start_link"),
        "Erlang nodes: {:?}",
        erl_pf.nodes
    );
}

#[test]
fn swift_vapor_routes_outbound_urls_and_objc_main_entrypoint() {
    let swift_src = r#"
import Vapor

func routes(_ app: Application) throws {
    app.get("/v1/orders") { req in
        return "ok"
    }
    app.post("/v1/orders") { req in
        let _ = URL(string: "https://api.stripe.acme.io/v1/charges")
        return "created"
    }
}
"#;
    let swift_delta = parse_typed_l4("Sources/App/routes.swift", swift_src);
    let routes: Vec<(EndpointVerb, &str)> = swift_delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((ep.http_method, ep.route.as_str())),
            _ => None,
        })
        .collect();
    assert!(routes.contains(&(EndpointVerb::Get, "/v1/orders")), "got {routes:?}");
    assert!(routes.contains(&(EndpointVerb::Post, "/v1/orders")), "got {routes:?}");
    assert!(
        has_typed_node(&swift_delta, NodeKind::ExternalService, "api.stripe.acme.io"),
        "expected Swift outbound ExternalService; got {:?}",
        swift_delta.nodes
    );

    let objc_src = r#"
#import <Foundation/Foundation.h>

int main(int argc, const char * argv[]) {
    @autoreleasepool {
        NSLog(@"boot");
    }
    return 0;
}
"#;
    let objc_delta = parse_typed_l4("src/main.m", objc_src);
    assert!(
        has_typed_node(&objc_delta, NodeKind::EntryPoint, "main"),
        "ObjC int main() must emit EntryPoint under typed bridge; got {:?}",
        objc_delta.nodes
    );
}

// ===========================================================================
// 4. Dart, Zig, Haskell, OCaml, Lua
// ===========================================================================

#[test]
fn dart_zig_haskell_ocaml_and_lua_semantics() {
    let dart_src = r#"
void main() {
  final router = Router();
  router.get('/v1/items', listItems);
  router.post('/v1/items', createItem);
  final endpoint = 'https://api.dart.acme.io/v1/sync';
}
"#;
    let dart_delta = parse_typed_l4("lib/main.dart", dart_src);
    assert!(
        has_typed_node(&dart_delta, NodeKind::EntryPoint, "main"),
        "Dart void main() must emit EntryPoint under typed bridge; got {:?}",
        dart_delta.nodes
    );
    assert!(
        dart_delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Endpoint(ep) if ep.route == "/v1/items")),
        "Dart router routes missing; got {:?}",
        dart_delta.nodes
    );
    assert!(
        has_typed_node(&dart_delta, NodeKind::ExternalService, "api.dart.acme.io"),
        "Dart outbound URL missing; got {:?}",
        dart_delta.nodes
    );

    let zig_src = r#"
const std = @import("std");

pub fn main() !void {
    std.debug.print("ready\n", .{});
}
"#;
    let zig_delta = parse_typed_l4("src/main.zig", zig_src);
    assert!(
        has_typed_node(&zig_delta, NodeKind::EntryPoint, "main"),
        "Zig pub fn main() must emit EntryPoint under typed bridge; got {:?}",
        zig_delta.nodes
    );

    let hs_src = r#"
module Main where

fetchOrders :: String
fetchOrders = "https://api.haskell.acme.io/v1/orders"

main :: IO ()
main = putStrLn fetchOrders
"#;
    let hs_delta = parse_typed_l4("app/Main.hs", hs_src);
    assert!(
        has_typed_node(&hs_delta, NodeKind::EntryPoint, "main"),
        "Haskell main must emit EntryPoint under typed bridge; got {:?}",
        hs_delta.nodes
    );
    assert!(
        has_typed_node(&hs_delta, NodeKind::ExternalService, "api.haskell.acme.io"),
        "Haskell outbound URL missing; got {:?}",
        hs_delta.nodes
    );

    let ml_src = r#"
let start () =
  Dream.run
  @@ Dream.router [
    Dream.get "/v1/health" health_handler;
    Dream.post "/v1/orders" create_order;
  ]
"#;
    let ml_delta = parse_typed_l4("bin/server.ml", ml_src);
    let ml_routes: Vec<(EndpointVerb, &str)> = ml_delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((ep.http_method, ep.route.as_str())),
            _ => None,
        })
        .collect();
    assert!(ml_routes.contains(&(EndpointVerb::Get, "/v1/health")), "OCaml got {ml_routes:?}");
    assert!(ml_routes.contains(&(EndpointVerb::Post, "/v1/orders")), "OCaml got {ml_routes:?}");

    let lua_src = r#"
local function sync_orders()
  local url = "https://api.lua.acme.io/v1/sync"
  return url
end
"#;
    let lua_delta = parse_typed_l4("scripts/sync.lua", lua_src);
    assert!(
        has_typed_node(&lua_delta, NodeKind::ExternalService, "api.lua.acme.io"),
        "Lua outbound URL missing; got {:?}",
        lua_delta.nodes
    );
}

// ===========================================================================
// 5. Mainframe / ERP: ABAP & COBOL
// ===========================================================================

#[test]
fn abap_and_cobol_entrypoints_and_sql_tables() {
    let abap_src = r#"
REPORT z_orders_sync.

FORM fetch_orders.
  SELECT vbeln erdat FROM vbak INTO TABLE @DATA(lt_orders).
ENDFORM.
"#;
    let abap_delta = parse_typed_l4("src/z_orders_sync.abap", abap_src);
    assert!(
        has_typed_node(&abap_delta, NodeKind::EntryPoint, "z_orders_sync"),
        "ABAP REPORT should emit EntryPoint; got {:?}",
        abap_delta.nodes
    );

    let cobol_src = r#"
       IDENTIFICATION DIVISION.
       PROGRAM-ID. BILLING-BATCH.
       PROCEDURE DIVISION.
       MAIN-PARA.
           EXEC SQL
             SELECT CUST_ID FROM CUSTOMERS
           END-EXEC.
           STOP RUN.
"#;
    let cobol_delta = parse_typed_l4("cobol/BILLING.cbl", cobol_src);
    assert!(
        has_typed_node(&cobol_delta, NodeKind::EntryPoint, "BILLING-BATCH"),
        "COBOL PROGRAM-ID must emit EntryPoint under typed bridge; got {:?}",
        cobol_delta.nodes
    );
    assert!(
        has_typed_node(&cobol_delta, NodeKind::Table, "CUSTOMERS")
            || has_typed_node(&cobol_delta, NodeKind::Table, "customers"),
        "COBOL EXEC SQL should emit CUSTOMERS Table; got {:?}",
        cobol_delta.nodes
    );
}

// ===========================================================================
// 6. Remaining Infra Languages: Bicep, Ansible, Nix, Rego, Starlark, Shell, Makefile
// ===========================================================================

#[test]
fn remaining_infra_languages_bicep_ansible_nix_rego_starlark_shell_make() {
    let bicep_src = r#"
resource storage 'Microsoft.Storage/storageAccounts@2023-01-01' = {
  name: 'acmeordersstore'
  location: 'eastus'
}
resource sqlDb 'Microsoft.Sql/servers/databases@2022-05-01-preview' = {
  name: 'orders-sql-db'
  location: 'eastus'
}
"#;
    let bicep_delta = parse_typed_l4("infra/main.bicep", bicep_src);
    assert!(
        bicep_delta
            .nodes
            .iter()
            .any(|n| matches!(n.kind(), NodeKind::CloudResource | NodeKind::Database)),
        "Bicep should emit CloudResource/Database; got {:?}",
        bicep_delta.nodes
    );

    let ansible_src = r#"
- name: Deploy Orders API
  hosts: webservers
  roles:
    - nginx
  tasks:
    - name: Restart service
      ansible.builtin.service:
        name: orders
        state: restarted
"#;
    let ansible_delta = parse_typed_l4("ansible/playbooks/deploy.yml", ansible_src);
    assert!(
        has_typed_node(&ansible_delta, NodeKind::Job, "Deploy Orders API"),
        "Ansible playbook should emit Job; got {:?}",
        ansible_delta.nodes
    );

    let nix_src = r#"
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };
  outputs = { self, nixpkgs }: {
    packages.x86_64-linux.default = nixpkgs.legacyPackages.x86_64-linux.hello;
  };
}
"#;
    let nix_delta = parse_typed_l4("flake.nix", nix_src);
    assert!(
        has_typed_node(&nix_delta, NodeKind::Package, "nixpkgs"),
        "Nix flake inputs should emit Package(nixpkgs); got {:?}",
        nix_delta.nodes
    );

    let rego_src = r#"
package orders.authz

default allow := false

allow if {
    input.user.role == "admin"
}

test_allow_admin if {
    allow with input as {"user": {"role": "admin"}}
}
"#;
    let rego_delta = parse_typed_l4("policies/authz.rego", rego_src);
    assert!(
        has_typed_node(&rego_delta, NodeKind::Policy, "orders.authz"),
        "Rego package must emit Policy under typed bridge (out.file_namespace seeded); got {:?}",
        rego_delta.nodes
    );
    assert!(
        has_typed_node(&rego_delta, NodeKind::Policy, "allow"),
        "Rego rule must emit Policy(allow); got {:?}",
        rego_delta.nodes
    );

    let bazel_src = r#"
rust_binary(
    name = "ce_server",
    srcs = ["src/main.rs"],
    deps = ["//crates/core:ontology"],
)
"#;
    let bazel_delta = parse_typed_l4("cli/BUILD.bazel", bazel_src);
    assert!(
        !bazel_delta.nodes.is_empty() || !bazel_delta.unresolved_refs.is_empty(),
        "Bazel BUILD file should emit targets/deps; got nodes={:?} refs={:?}",
        bazel_delta.nodes,
        bazel_delta.unresolved_refs
    );

    let sh_src = r#"#!/usr/bin/env bash
set -euo pipefail
curl -X POST https://hooks.acme.io/v1/deploy -d '{"ok":true}'
"#;
    let sh_delta = parse_typed_l4("scripts/deploy.sh", sh_src);
    assert!(
        has_typed_node(&sh_delta, NodeKind::ExternalService, "hooks.acme.io"),
        "Shell curl https://... should emit ExternalService; got {:?}",
        sh_delta.nodes
    );

    let mk_src = r#"
.PHONY: build test

build:
	cargo build --release

test: build
	cargo test
"#;
    let mk_pf = parse_full("Makefile", mk_src);
    assert!(
        mk_pf.nodes.iter().any(|n| n.name == "build"),
        "Makefile targets missing; got {:?}",
        mk_pf.nodes
    );
}

// ===========================================================================
// 7. Cross-Cutting Resilience: Empty, Severely Malformed, Multi-Byte UTF-8
// ===========================================================================

#[test]
fn empty_and_severely_malformed_files_never_panic_across_18_parsers() {
    let cases: &[(&str, &str)] = &[
        ("a.cs", "public class {{{{{ [HttpGet("),
        ("a.ts", "import { from 'express'; const x = ((( => {"),
        ("a.py", "def broken(:\n    @app.get('/x'\n    class ???"),
        ("a.go", "package main\nfunc ((( { fmt.Println(\"unclosed"),
        ("a.rs", "fn main( { #[get(\"/x\")] impl ??? for {{{{"),
        ("a.java", "public class Broken { @GetMapping( void f( {"),
        ("a.kt", "fun broken( @GET( class {{{"),
        ("a.php", "<?php class Broken { #[Route( function ((("),
        ("a.rb", "class Broken\n def foo(\n end end end"),
        ("a.cpp", "int main( { std::vector<int>>> x = {{{;"),
        ("a.sql", "SELECT * FROM (( WHERE JOIN INSERT INTO"),
        ("a.tf", "resource \"aws_s3_bucket\" \"x\" { unclosed = [[["),
        ("a.yaml", "key: [unclosed\n  - : : :\n\tbad"),
        ("a.json", "{ \"ConnectionStrings\": { \"Default\": "),
        ("a.xml", "<mapper><select id=\"x\">SELECT * FROM <unclosed"),
        ("a.cfc", "<cfcomponent><cfquery datasource=\"db\">SELECT * FROM"),
        ("a.pl", "sub broken { my $x = <<'EOF'; unclosed"),
        ("a.rego", "package broken\nallow if { {{{{"),
    ];

    for &(path, malformed) in cases {
        let _empty = parse_typed_l4(path, "");
        let _ws = parse_typed_l4(path, "   \n\t\r\n   ");
        let _bad = parse_typed_l4(path, malformed);
        let _bad_full = parse_full(path, malformed);
    }
}

#[test]
fn multibyte_utf8_identifiers_strings_and_sql_never_panic_across_major_languages() {
    let utf8_cases: &[(&str, &str)] = &[
        (
            "src/Utf8.cs",
            r#"
using Microsoft.AspNetCore.Mvc;
[ApiController]
[Route("api/заказы")]
public class ЗаказыController : ControllerBase {
    [HttpGet("поиск")]
    public string Find() => "SELECT id, '🚀 привет 世界' FROM заказы_orders WHERE tag = 'тест'";
}
"#,
        ),
        (
            "src/utf8.ts",
            r#"
import express from 'express';
const app = express();
// Комментарий с эмодзи 🚀 и 日本語
app.get('/api/товары', async () => {
  await fetch('https://api.acme.io/v1/каталог?q=привет');
});
"#,
        ),
        (
            "src/utf8.py",
            r#"
from fastapi import FastAPI
app = FastAPI()
@app.get("/api/пользователи")
def list_users():
    q = "SELECT 'привет 世界 🚀' FROM users_utf8"
    return q
"#,
        ),
        (
            "cmd/utf8/main.go",
            r#"
package main
import "net/http"
func main() {
    // こんにちは 🚀
    http.HandleFunc("GET /api/статус", func(w http.ResponseWriter, r *http.Request) {})
}
"#,
        ),
        (
            "src/utf8.rs",
            r#"
use actix_web::get;
#[get("/api/проверка")]
async fn check() {
    let _msg = "привет мир 🚀 日本語";
}
"#,
        ),
        (
            "src/Utf8.java",
            r#"
import org.springframework.web.bind.annotation.*;
@RestController
@RequestMapping("/api/клиенты")
public class Utf8Controller {
    @GetMapping("/список")
    public String list() { return "привет 🚀"; }
}
"#,
        ),
    ];

    for &(path, src) in utf8_cases {
        let delta = parse_typed_l4(path, src);
        let _pf = parse_full(path, src);
        assert!(
            delta
                .nodes
                .iter()
                .any(|n| matches!(n.kind(), NodeKind::Endpoint | NodeKind::EntryPoint)),
            "UTF-8 file {path} should still extract Endpoint/EntryPoint cleanly; got {:?}",
            delta.nodes
        );
    }
}

// ===========================================================================
// 8. Cross-Language Test-File Suppression Matrix
// ===========================================================================

#[test]
fn test_files_across_major_languages_suppress_production_endpoints_and_external_calls() {
    let test_cases: &[(&str, &str)] = &[
        (
            "internal/orders_test.go",
            r#"
package orders
import (
    "net/http"
    "testing"
)
func TestRoutes(t *testing.T) {
    http.HandleFunc("GET /should-not-leak-go", nil)
    http.Get("https://leak-go.example.org/v1")
}
"#,
        ),
        (
            "src/orders.spec.ts",
            r#"
import express from 'express';
const app = express();
app.get('/should-not-leak-ts', () => {});
fetch('https://leak-ts.example.org/v1');
"#,
        ),
        (
            "Tests/OrdersControllerTests.cs",
            r#"
using Microsoft.AspNetCore.Mvc;
[ApiController]
[Route("api/leak")]
public class FakeController : ControllerBase {
    [HttpGet("should-not-leak-cs")]
    public void Fake() {}
}
"#,
        ),
        (
            "tests/test_orders.py",
            r#"
from fastapi import FastAPI
import requests
app = FastAPI()
@app.get("/should-not-leak-py")
def fake():
    requests.get("https://leak-py.example.org/v1")
"#,
        ),
        (
            "src/test/java/OrdersControllerTest.java",
            r#"
import org.springframework.web.bind.annotation.*;
@RestController
public class FakeJavaController {
    @GetMapping("/should-not-leak-java")
    public void fake() {}
}
"#,
        ),
    ];

    for &(path, src) in test_cases {
        let delta = parse_typed_l4(path, src);
        assert!(
            !delta.nodes.iter().any(|n| matches!(
                n.kind(),
                NodeKind::Endpoint | NodeKind::ExternalService | NodeKind::Topic
            )),
            "test file {path} must NOT emit production Endpoint/ExternalService/Topic; got {:?}",
            delta.nodes
        );
        assert!(
            !has_typed_edge(&delta, RelationshipKind::ServiceCall),
            "test file {path} must NOT emit ServiceCall edge; got {:?}",
            delta.edges
        );
    }
}
