//! Comprehensive E2E tests for Phase 2 (`ProjectParser`s & IaC: Bazel, Pulumi, Serverless,
//! vcxproj, Meson, vcpkg, Conan, Deno, Rush, Conda) and Phase 3 (PL/SQL, 6 server-side HTML
//! template engines, R/Rmd, Julia, Fortran, Salesforce Apex, Delphi, Solidity, Move,
//! SystemVerilog/Verilog, VHDL).

#[path = "helpers/semantics_harness.rs"]
mod harness;

use ce_ontology::NodeKind;
use ce_parser_sdk::ParseContext;
use ce_uast::{CallSyntaxKind, NodePayload};
use harness::{has_typed_node, parse_full, parse_typed_l4, sdk_registry};

// ===========================================================================
// 0. Registry Inventory & Zero-Collision Sanity
// ===========================================================================

#[test]
fn registry_contains_all_phase_1_2_3_parsers_without_collisions() {
    let reg = sdk_registry();
    let file_count = reg.all_file_parsers().len();
    let proj_count = reg.all_project_parsers().len();
    eprintln!(
        "CodeExplorer Registry Inventory: {} FileParsers, {} ProjectParsers",
        file_count, proj_count
    );
    // Print exact parser lists for verification when running with --nocapture
    assert!(
        file_count >= 80,
        "expected >= 80 FileParsers across 26 crates, got {file_count}"
    );
    assert!(
        proj_count >= 46,
        "expected >= 46 ProjectParsers across 26 crates, got {proj_count}"
    );

    // Verify exact path routing for all new extensions / special filenames
    let expected_routes = [
        ("Pulumi.yaml", "pulumi"),
        ("serverless.yml", "serverless"),
        ("sql/billing.pkb", "sql"),
        ("templates/orders.html", "jinja"),
        ("views/orders.blade.php", "blade"),
        ("views/orders.twig", "twig"),
        ("app/views/orders.html.erb", "erb"),
        ("templates/orders.gohtml", "gotemplate"),
        ("views/orders.hbs", "js_template"),
        ("views/orders.ejs", "js_template"),
        ("analysis/model.R", "r"),
        ("reports/kpi.Rmd", "r"),
        ("src/solver.jl", "julia"),
        ("src/kernel.f90", "fortran"),
        ("force-app/main/default/classes/OrderApi.cls", "apex"),
        ("force-app/main/default/triggers/OrderTrigger.trigger", "apex"),
        ("src/BillingUnit.pas", "delphi"),
        ("contracts/Vault.sol", "solidity"),
        ("sources/vault.move", "move"),
        ("rtl/alu_top.sv", "verilog"),
        ("rtl/alu_top.vhd", "vhdl"),
    ];
    for (path, expected_id) in expected_routes {
        let got = reg
            .get_for_path(path)
            .unwrap_or_else(|| panic!("no FileParser matched {path}"))
            .id()
            .as_str();
        assert_eq!(got, expected_id, "wrong FileParser for {path}");
    }

    // Drift-proof cross-check invariant: every FileParser's `supports_live_uast_hooks()`
    // and every LanguageSemantics' `requires_live_uast()` must agree across the registry,
    // and every Phase 1/2/3 parser with an L4 UAST hook must return `true`.
    let sem_reg = ce_indexing::SemanticsRegistry::with_all_platforms();
    for live_hook_id in [
        "avro",
        "jupyter",
        "properties",
        "reverse_proxy",
        "pulumi",
        "serverless",
        "jinja",
        "blade",
        "twig",
        "erb",
        "gotemplate",
        "js_template",
        "r",
        "julia",
        "apex",
        "delphi",
        "solidity",
        "move",
    ] {
        let id = ce_parser_sdk::ParserId(live_hook_id);
        assert!(
            reg.supports_live_uast_hooks(id),
            "FileParser `{live_hook_id}` must return supports_live_uast_hooks() == true!"
        );
        assert!(
            sem_reg.get(id).requires_live_uast_for_l4(),
            "LanguageSemantics `{live_hook_id}` must return requires_live_uast() == true!"
        );
    }
    for fp in reg.all_file_parsers() {
        let id = fp.id();
        let fp_live = reg.supports_live_uast_hooks(id);
        let sem_live = sem_reg.get(id).requires_live_uast_for_l4();
        assert_eq!(
            fp_live, sem_live,
            "Parser `{}` supports_live_uast_hooks() ({fp_live}) must match LanguageSemantics::requires_live_uast() ({sem_live})!",
            id.as_str()
        );
    }

    // Dual manifest+source parsers must NOT be skipped by Layer 3/4!
    for dual_manifest in ["Pulumi.yaml", "serverless.yml", "BUILD.bazel", "MODULE.bazel"] {
        assert!(
            reg.manifest_is_also_source(dual_manifest),
            "Manifest `{dual_manifest}` must return manifest_is_also_source = true!"
        );
    }
}

// ===========================================================================
// 1. Phase 2: Project Parsers & IaC Semantics
// ===========================================================================

fn find_project_parser_id(path: &str, content: &str) -> (String, Vec<String>, Vec<String>) {
    let reg = sdk_registry();
    let pp = reg
        .match_manifest_parser(path)
        .unwrap_or_else(|| panic!("no ProjectParser matched {path}"));
    let ctx = ParseContext::new(path, content);
    let (arena, root) = pp
        .parse_manifest_to_uast(&ctx)
        .unwrap_or_else(|e| panic!("ProjectParser {} failed on {path}: {e}", pp.id()));
    let mut pkgs = Vec::new();
    let mut refs = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(node) = arena.get(id) {
            match &node.payload {
                NodePayload::PackageDependency { name, .. } => {
                    pkgs.push(arena.slice_trimmed(*name, content).to_owned());
                }
                NodePayload::ProjectReference { target_path, .. } => {
                    refs.push(arena.slice_trimmed(*target_path, content).to_owned());
                }
                NodePayload::FileEntry { path, .. } => {
                    refs.push(arena.slice_trimmed(*path, content).to_owned());
                }
                _ => {}
            }
        }
        true
    });
    (pp.id().as_str().to_owned(), pkgs, refs)
}

#[test]
fn phase2_project_parsers_extract_manifests_deps_and_workspace_refs() {
    // 1. Bazel MODULE.bazel & BUILD.bazel
    let (id, pkgs, _) = find_project_parser_id(
        "MODULE.bazel",
        r#"module(name = "acme_mono", version = "1.0.0")
bazel_dep(name = "rules_rust", version = "0.48.0")
bazel_dep(name = "protobuf", version = "27.0")
"#,
    );
    assert_eq!(id, "infra.bazel");
    assert!(pkgs.iter().any(|p| p == "rules_rust"));
    assert!(pkgs.iter().any(|p| p == "protobuf"));

    let (id, _, refs) = find_project_parser_id(
        "services/api/BUILD.bazel",
        r#"rust_binary(
    name = "api_server",
    deps = ["//libs/common:common", "@crates//:tokio"],
)
"#,
    );
    assert_eq!(id, "infra.bazel");
    assert!(refs.iter().any(|r| r.contains("libs/common")));

    // 2. C++: vcxproj, meson, vcpkg, conan
    let (id, _, refs) = find_project_parser_id(
        "native/App.vcxproj",
        r#"<Project><PropertyGroup><RootNamespace>BillingApp</RootNamespace><ConfigurationType>Application</ConfigurationType></PropertyGroup><ItemGroup><ProjectReference Include="..\Core\Core.vcxproj" /></ItemGroup></Project>"#,
    );
    assert_eq!(id, "cpp.vcxproj");
    assert!(refs.iter().any(|r| r.contains("Core.vcxproj")));

    let (id, pkgs, refs) = find_project_parser_id(
        "native/meson.build",
        r#"project('engine', 'cpp')
dep_ssl = dependency('openssl')
subdir('renderer')
executable('engine', 'main.cpp', dependencies: [dep_ssl])
"#,
    );
    assert_eq!(id, "cpp.meson");
    assert!(pkgs.iter().any(|p| p == "openssl"));
    assert!(refs.iter().any(|r| r == "renderer"));

    let (id, pkgs, _) = find_project_parser_id(
        "vcpkg.json",
        r#"{"name": "engine", "dependencies": ["fmt", {"name": "boost-asio"}]}"#,
    );
    assert_eq!(id, "cpp.vcpkg");
    assert!(pkgs.iter().any(|p| p == "fmt"));
    assert!(pkgs.iter().any(|p| p == "boost-asio"));

    let (id, pkgs, _) = find_project_parser_id(
        "conanfile.txt",
        "[requires]\nzlib/1.3.1\nopenssl/3.2.0\n",
    );
    assert_eq!(id, "cpp.conan");
    assert!(pkgs.iter().any(|p| p == "zlib"));
    assert!(pkgs.iter().any(|p| p == "openssl"));

    // 3. JS/TS: Deno & Rush
    let (id, pkgs, refs) = find_project_parser_id(
        "deno.jsonc",
        r#"{
  // Deno workspace
  "name": "@acme/edge",
  "workspace": ["./packages/api", "./packages/shared"],
  "imports": {
    "hono": "jsr:@hono/hono@^4.0.0",
    "zod": "npm:zod@^3.22.0"
  }
}"#,
    );
    assert_eq!(id, "js.deno");
    assert!(pkgs.iter().any(|p| p.contains("hono")));
    assert!(pkgs.iter().any(|p| p == "zod"));
    assert!(refs.iter().any(|r| r.contains("packages/api")));

    let (id, _, refs) = find_project_parser_id(
        "rush.json",
        r#"{"projects": [{"packageName": "@acme/web", "projectFolder": "apps/web"}]}"#,
    );
    assert_eq!(id, "js.rush");
    assert!(refs.iter().any(|r| r == "apps/web"));

    // 4. Python Conda
    let (id, pkgs, _) = find_project_parser_id(
        "environment.yml",
        "name: ml-env\ndependencies:\n  - python=3.11\n  - numpy=1.26\n  - pip:\n    - fastapi>=0.110\n",
    );
    assert_eq!(id, "python.conda");
    assert!(pkgs.iter().any(|p| p == "numpy"));
    assert!(pkgs.iter().any(|p| p == "fastapi"));
}

#[test]
fn pulumi_and_serverless_emit_cloud_endpoints_databases_topics_and_jobs() {
    let pulumi_yaml = r#"name: billing-infra
runtime: yaml
resources:
  ordersDb:
    type: aws:rds/instance:Instance
    properties:
      engine: postgres
  orderEvents:
    type: aws:sqs/queue:Queue
  invoicesBucket:
    type: aws:s3/bucket:Bucket
"#;
    let p_delta = parse_typed_l4("infra/Pulumi.yaml", pulumi_yaml);
    assert!(has_typed_node(&p_delta, NodeKind::Database, "ordersDb"));
    assert!(has_typed_node(&p_delta, NodeKind::Topic, "orderEvents"));
    assert!(has_typed_node(
        &p_delta,
        NodeKind::CloudResource,
        "invoicesBucket"
    ));

    let sls_yaml = r#"service: orders-sls
provider:
  name: aws
  runtime: nodejs20.x
functions:
  createOrder:
    handler: src/orders.create
    events:
      - httpApi:
          method: post
          path: /api/orders
      - sqs: arn:aws:sqs:us-east-1:123456:orders-queue
  nightlyReconcile:
    handler: src/reconcile.run
    events:
      - schedule: rate(1 day)
resources:
  Resources:
    OrdersTable:
      Type: AWS::DynamoDB::Table
      Properties:
        TableName: Orders
"#;
    let s_delta = parse_typed_l4("serverless.yml", sls_yaml);
    assert!(has_typed_node(
        &s_delta,
        NodeKind::Endpoint,
        "POST /api/orders"
    ));
    assert!(has_typed_node(&s_delta, NodeKind::Topic, "orders-queue"));
    assert!(has_typed_node(&s_delta, NodeKind::Job, "nightlyReconcile"));
    assert!(has_typed_node(&s_delta, NodeKind::Table, "Orders"));
}

// ===========================================================================
// 2. Phase 3A: Procedural SQL + 6 Server-Side HTML Templates
// ===========================================================================

#[test]
fn plsql_package_extracts_package_procedures_and_sql_table_lineage() {
    let pkb = r#"CREATE OR REPLACE PACKAGE BODY billing_pkg AS
  PROCEDURE close_invoice(p_id NUMBER) IS
  BEGIN
    UPDATE invoices SET status = 'CLOSED' WHERE id = p_id;
    INSERT INTO audit_log (invoice_id) VALUES (p_id);
  END close_invoice;
END billing_pkg;
/
"#;
    let pf = parse_full("db/billing_pkg.pkb", pkb);
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "billing_pkg"),
        "PL/SQL package Type missing"
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name.contains("close_invoice")),
        "PL/SQL procedure Function missing"
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name.eq_ignore_ascii_case("invoices")),
        "PL/SQL Table `invoices` missing"
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name.eq_ignore_ascii_case("audit_log")),
        "PL/SQL Table `audit_log` missing"
    );
}

#[test]
fn html_templates_extract_includes_macros_forms_htmx_and_spliced_scripts() {
    // Jinja2
    let jinja = r#"{% extends "layouts/base.html" %}
{% include "partials/cart.html" %}
{% macro render_item(item) %}<li>{{ item.name }}</li>{% endmacro %}
<form method="post" action="/api/orders">
  <button hx-delete="/api/orders/{{ id }}">Cancel</button>
</form>
<script>
  fetch("https://analytics.acme.io/events");
</script>
"#;
    let jpf = parse_full("templates/orders.html", jinja);
    assert!(
        jpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "render_item")
    );
    assert!(
        jpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("/api/orders"))
    );
    assert!(
        jpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("analytics.acme.io"))
    );

    // Blade
    let blade = r#"@extends('layouts.app')
@include('partials.nav')
@section('content')
<form method="POST" action="/checkout/submit"></form>
@endsection
"#;
    let bpf = parse_full("resources/views/checkout.blade.php", blade);
    assert!(
        bpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("/checkout/submit"))
    );

    // ERB
    let erb = r#"<%= render partial: "shared/header" %>
<form action="/sessions" method="post"></form>
"#;
    let epf = parse_full("app/views/login.html.erb", erb);
    assert!(
        epf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("/sessions"))
    );

    // Go template
    let gohtml = r#"{{ define "orderRow" }}<tr hx-get="/api/orders/detail"></tr>{{ end }}"#;
    let gpf = parse_full("web/orders.gohtml", gohtml);
    assert!(
        gpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "orderRow")
    );
    assert!(
        gpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("/api/orders/detail"))
    );

    // Handlebars / EJS
    let hbs = r#"{{> navbar }}
<form method="post" action="/api/subscribe"></form>
"#;
    let hpf = parse_full("views/home.hbs", hbs);
    assert!(
        hpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("/api/subscribe"))
    );
}

// ===========================================================================
// 3. Phase 3B: Scientific, Enterprise, Web3, and Hardware HDL
// ===========================================================================

#[test]
fn scientific_r_julia_fortran_extract_symbols_endpoints_http_and_sql() {
    // R script with Plumber API, httr call, and DBI SQL query
    let r_src = r#"library(plumber)
library(DBI)
library(httr)

#* @get /api/forecast
get_forecast <- function(con) {
  rows <- DBI::dbGetQuery(con, "SELECT sku, demand FROM forecasts")
  httr::POST("https://ml.acme.io/score")
  rows
}
"#;
    let rpf = parse_full("R/api.R", r_src);
    assert!(
        rpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /api/forecast")
    );
    assert!(
        rpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("ml.acme.io"))
    );
    assert!(
        rpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "forecasts")
    );

    // R Markdown with spliced SQL chunk
    let rmd_src = r#"# Revenue Report
```{sql}
SELECT id, total FROM invoices;
```
```{r}
calc_total <- function(df) { sum(df$total) }
```
"#;
    let rmd_pf = parse_full("reports/revenue.Rmd", rmd_src);
    assert!(
        rmd_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "invoices")
    );
    assert!(
        rmd_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "calc_total")
    );

    // Julia with Genie route, HTTP client, and LibPQ SQL
    let jl_src = r#"module ForecastSvc
using HTTP, Genie, LibPQ

struct DemandModel
    horizon::Int
end

function run_forecast(conn)
    Genie.route("/api/predict")
    HTTP.post("https://metrics.acme.io/ingest")
    LibPQ.execute(conn, "INSERT INTO predictions VALUES (1)")
end
end
"#;
    let jl_pf = parse_full("src/forecast.jl", jl_src);
    assert!(
        jl_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "DemandModel")
    );
    assert!(
        jl_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name.contains("/api/predict"))
    );
    assert!(
        jl_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("metrics.acme.io"))
    );
    assert!(
        jl_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "predictions")
    );

    // Fortran module + derived type + subroutine + call
    let f90_src = r#"module solver_mod
  use lin_alg
  type :: GridState
    real :: dt
  end type
contains
  subroutine step_grid()
    call solve_matrix()
  end subroutine
end module
"#;
    let f_pf = parse_full("src/solver.f90", f90_src);
    assert!(
        f_pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "GridState")
    );
    assert!(
        f_pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "step_grid")
    );

    // Scientific project manifests
    let (id, pkgs, _) = find_project_parser_id(
        "DESCRIPTION",
        "Package: forecastR\nImports: dplyr, httr (>= 1.4.0)\n",
    );
    assert_eq!(id, "scientific.r");
    assert!(pkgs.iter().any(|p| p == "dplyr"));

    let (id, pkgs, _) = find_project_parser_id(
        "Project.toml",
        "name = \"ForecastSvc\"\nuuid = \"12345678-1234-1234-1234-1234567890ab\"\n[deps]\nHTTP = \"cd3eb016\"\n",
    );
    assert_eq!(id, "scientific.julia");
    assert!(pkgs.iter().any(|p| p == "HTTP"));

    let (id, pkgs, _) = find_project_parser_id(
        "fpm.toml",
        "name = \"solver\"\n[dependencies]\nstdlib = { git = \"https://github.com/fortran-lang/stdlib\" }\n",
    );
    assert_eq!(id, "scientific.fpm");
    assert!(pkgs.iter().any(|p| p == "stdlib"));
}

#[test]
fn enterprise_apex_and_delphi_extract_rest_triggers_soql_http_and_manifests() {
    // Salesforce Apex REST Resource + SOQL + HttpRequest + EventBus
    let apex_cls = r#"@RestResource(urlMapping='/orders/*')
global with sharing class OrderRestApi {
    @HttpGet
    global static List<Order> getOrders() {
        List<Account> items = [SELECT Id, Status FROM Account WHERE Status = 'Active'];
        HttpRequest req = new HttpRequest();
        req.setEndpoint('https://erp.acme.io/sync');
        EventBus.publish('OrderSynced__e');
        return items;
    }
}
"#;
    let apf = parse_full("force-app/classes/OrderRestApi.cls", apex_cls);
    assert!(
        apf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /orders/*")
    );
    assert!(
        apf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name.eq_ignore_ascii_case("Account"))
    );
    assert!(
        apf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("erp.acme.io"))
    );
    assert!(
        apf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "OrderSynced__e")
    );

    // Salesforce Apex Trigger -> EntryPoint + SObject Table
    let apex_trg = r#"trigger OrderTrigger on Order (before insert, after update) {
    OrderService.validate();
}
"#;
    let tpf = parse_full("force-app/triggers/OrderTrigger.trigger", apex_trg);
    assert!(
        tpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::EntryPoint && n.name == "OrderTrigger")
    );
    assert!(
        tpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "Order")
    );

    // Delphi unit with class, HTTP call, and embedded SQL
    let pas = r#"unit BillingUnit;
interface
uses System.SysUtils, IdHTTP;
type
  TBillingService = class(TObject)
    procedure SyncInvoices;
  end;
implementation
procedure TBillingService.SyncInvoices;
begin
  Query.SQL.Text := 'SELECT id, amount FROM invoices';
  IdHttp.Get('https://payments.acme.io/status');
end;
end.
"#;
    let dpf = parse_full("src/BillingUnit.pas", pas);
    assert!(
        dpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "TBillingService")
    );
    assert!(
        dpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "invoices")
    );
    assert!(
        dpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("payments.acme.io"))
    );

    // Enterprise manifests
    let (id, _, refs) = find_project_parser_id(
        "sfdx-project.json",
        r#"{"packageDirectories": [{"path": "force-app", "default": true}]}"#,
    );
    assert_eq!(id, "enterprise.sfdx");
    assert!(refs.iter().any(|r| r == "force-app"));

    let (id, _, _) = find_project_parser_id(
        "Billing.dproj",
        r#"<Project><PropertyGroup><MainSource>Billing.dpr</MainSource></PropertyGroup></Project>"#,
    );
    assert_eq!(id, "enterprise.delphi");
}

#[test]
fn web3_and_hdl_extract_contracts_rpc_endpoints_events_and_hw_instantiations() {
    // Solidity
    let sol = r#"pragma solidity ^0.8.20;
import "@openzeppelin/contracts/token/ERC20/IERC20.sol";

contract TreasuryVault is Ownable {
    event Deposited(address indexed sender, uint256 amount);

    function deposit() external payable {
        emit Deposited(msg.sender, msg.value);
    }
}
"#;
    let spf = parse_full("contracts/TreasuryVault.sol", sol);
    assert!(
        spf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "TreasuryVault")
    );
    assert!(
        spf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.name == "deposit")
    );
    assert!(
        spf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Member && n.name == "Deposited")
    );
    assert!(
        !spf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint),
        "Solidity contract methods must NOT emit phantom Endpoint nodes; got {:?}",
        spf.nodes
    );
    assert!(
        !spf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic),
        "Solidity contract events must NOT emit phantom broker Topic nodes; got {:?}",
        spf.nodes
    );

    // Move
    let mv = r#"module treasury::vault {
    use std::signer;
    struct Vault has key { balance: u64 }
    public entry fun withdraw(account: &signer, amount: u64) {
        signer::address_of(account);
    }
}
"#;
    let mpf = parse_full("sources/vault.move", mv);
    assert!(
        mpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "Vault")
    );
    assert!(
        mpf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name == "RPC /treasury::vault/withdraw")
    );

    // Web3 manifests
    let (id, _, _) = find_project_parser_id("foundry.toml", "[profile.default]\nsrc = \"src\"\n");
    assert_eq!(id, "web3.foundry");

    let (id, pkgs, _) = find_project_parser_id(
        "Move.toml",
        "[package]\nname = \"Treasury\"\n[dependencies]\nAptosFramework = { git = \"https://github.com/aptos-labs/aptos-core\" }\n",
    );
    assert_eq!(id, "web3.move");
    assert!(pkgs.iter().any(|p| p == "AptosFramework"));

    // SystemVerilog
    let sv = r#"module alu_top (input logic clk);
  adder_core u_adder (.clk(clk));
  function automatic logic parity(input logic [7:0] d);
    return ^d;
  endfunction
endmodule
"#;
    let sv_pf = parse_full("rtl/alu_top.sv", sv);
    assert!(
        sv_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "alu_top")
    );
    let sv_parser = sdk_registry().get_for_path("rtl/alu_top.sv").expect("sv parser");
    let (sv_arena, _) = sv_parser
        .parse_to_uast(&ParseContext::new("rtl/alu_top.sv", sv))
        .expect("sv uast");
    assert!(sv_arena.all_calls.iter().any(|&cid| {
        matches!(
            sv_arena.get(cid).map(|n| &n.payload),
            Some(NodePayload::CallExpression {
                kind: CallSyntaxKind::Constructor,
                method,
                ..
            }) if sv_arena.slice_trimmed(*method, sv) == "adder_core"
        )
    }));

    // VHDL
    let vhd = r#"entity alu_top is
end entity alu_top;

architecture rtl of alu_top is
begin
  u_adder : entity work.adder_core port map (clk => clk);
end architecture rtl;
"#;
    let vhd_pf = parse_full("rtl/alu_top.vhd", vhd);
    assert!(
        vhd_pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Type && n.name == "alu_top")
    );
    let vhd_parser = sdk_registry().get_for_path("rtl/alu_top.vhd").expect("vhd parser");
    let (vhd_arena, _) = vhd_parser
        .parse_to_uast(&ParseContext::new("rtl/alu_top.vhd", vhd))
        .expect("vhd uast");
    assert!(vhd_arena.all_calls.iter().any(|&cid| {
        matches!(
            vhd_arena.get(cid).map(|n| &n.payload),
            Some(NodePayload::CallExpression {
                kind: CallSyntaxKind::Constructor,
                method,
                ..
            }) if vhd_arena.slice_trimmed(*method, vhd).contains("adder_core")
        )
    }));
}

#[test]
fn rust_parser_to_extract_layer3_counts_string_match_arms_and_matches_macro() {
    use ce_indexing::extract::{Layer3ExtractInput, extract_layer3_from_uast};
    use ce_ontology::NodeData;
    use ce_parser_rust::files::rust::RustParser;
    use ce_parser_sdk::{ExtractionPolicy, FileParser, ParserId};

    let src = r####"
fn classify_arm(s: &str, cond: bool) -> i32 {
    match s {
        "alpha" => 1,
        r#"raw"# => 2,
        "beta" if cond => 3,
        "gamma" | "delta" => 4,
        _ => 0,
    }
}

fn check_matches_macro(s: &str) -> bool {
    matches!(s, "a" | "b" | "c" | "d" | "e" | "f")
}
"####;

    let parser = RustParser;
    let ctx = ParseContext::new("src/match_arms.rs", src);
    let (arena, root) = parser.parse_to_uast(&ctx).expect("rust uast");
    let sem_reg = ce_indexing::SemanticsRegistry::with_all_platforms();
    let sem = sem_reg.get(ParserId("rust"));

    let input = Layer3ExtractInput {
        rel_path: "src/match_arms.rs",
        source: src,
        language: "rust",
        project_name: Some("demo"),
        is_test: false,
        runtime_family: 0,
        policy: ExtractionPolicy::CODE_DEFAULT,
    };
    let payload = extract_layer3_from_uast(&arena, root, &input, sem);

    let classify_fp = payload
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Function(fp) if n.name == "classify_arm" => Some(fp),
            _ => None,
        })
        .expect("classify_arm Function node");
    assert_eq!(
        classify_fp.string_match_arms, 5,
        "classify_arm should count 1 single + 1 raw + 1 guarded + 2 or-pattern literals = 5"
    );

    let matches_fp = payload
        .nodes
        .iter()
        .find_map(|n| match &n.data {
            NodeData::Function(fp) if n.name == "check_matches_macro" => Some(fp),
            _ => None,
        })
        .expect("check_matches_macro Function node");
    assert_eq!(
        matches_fp.string_match_arms, 6,
        "check_matches_macro should count all 6 string patterns in matches!()"
    );
}
