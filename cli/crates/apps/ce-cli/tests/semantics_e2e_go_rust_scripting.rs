//! Real-source-code semantics E2E tests for Go, Rust, Perl, ColdFusion, Ruby, and C++.
//!
//! Runs real parsers -> `UastArena` -> `ce-semantics` (`apply_uast_hook_typed` + `ExtensionRegistry`).

#[path = "helpers/semantics_harness.rs"]
mod harness;

use ce_ontology::{EndpointProtocol, EndpointVerb, NodeData, NodeKind, RelationshipKind};
use harness::{has_typed_edge, has_typed_node, parse_full, parse_typed_l4};

// ===========================================================================
// 1. Go Real-Code Semantics
// ===========================================================================

#[test]
fn go_gin_route_groups_gorm_table_and_main_entrypoint() {
    let src = r#"
package main

import (
    "github.com/gin-gonic/gin"
    "gorm.io/gorm"
)

type Order struct {
    ID uint
}

func (Order) TableName() string {
    return "sales_orders"
}

func main() {
    r := gin.Default()
    api := r.Group("/api/v1")
    api.GET("/orders/:id", getOrder)
    api.POST("/orders", createOrder)
}
"#;
    let delta = parse_typed_l4("cmd/server/main.go", src);
    // Go `cmd/<bin>/main.go` labels the EntryPoint after the parent command directory ("server").
    assert!(
        has_typed_node(&delta, NodeKind::EntryPoint, "server"),
        "expected Go cmd/server EntryPoint; got {:?}",
        delta.nodes
    );
    assert!(has_typed_node(&delta, NodeKind::Table, "sales_orders"));
    let routes: Vec<(EndpointVerb, &str)> = delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((ep.http_method, ep.route.as_str())),
            _ => None,
        })
        .collect();
    assert!(routes.contains(&(EndpointVerb::Get, "/api/v1/orders/:id")), "got {routes:?}");
    assert!(routes.contains(&(EndpointVerb::Post, "/api/v1/orders")), "got {routes:?}");
}

#[test]
fn go_grpc_server_gated_on_imports_and_plain_repo_does_not_false_positive() {
    let grpc_src = r#"
package server

import (
    "context"
    "google.golang.org/grpc"
)

type OrdersServer struct{}

func (s *OrdersServer) GetOrder(ctx context.Context, req *GetOrderRequest) (*GetOrderResponse, error) {
    _ = grpc.NewServer()
    return nil, nil
}
"#;
    let grpc_delta = parse_typed_l4("internal/grpc/orders.go", grpc_src);
    assert!(
        grpc_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => {
                ep.protocol == EndpointProtocol::Grpc
                    && ep.http_method == EndpointVerb::Rpc
                    && ep.route == "/OrdersService/GetOrder"
            }
            _ => false,
        }),
        "expected Go gRPC endpoint when grpc imported; got {:?}",
        grpc_delta.nodes
    );

    // Non-gRPC Go repository method with `(context.Context, *SearchQuery) (*Result, error)`
    // MUST NOT falsely emit a gRPC endpoint!
    let plain_src = r#"
package repo

import "context"

type OrderRepo struct{}

func (r *OrderRepo) Search(ctx context.Context, q *SearchQuery) (*SearchResult, error) {
    return nil, nil
}
"#;
    let plain_delta = parse_typed_l4("internal/repo/orders.go", plain_src);
    assert!(
        !plain_delta
            .nodes
            .iter()
            .any(|n| matches!(&n.data, NodeData::Endpoint(ep) if ep.protocol == EndpointProtocol::Grpc)),
        "non-gRPC Go method must not fabricate gRPC endpoint; got {:?}",
        plain_delta.nodes
    );
}

#[test]
fn go_net_http_go122_routes_cqrs_watermill_and_outbound_fn_scoping() {
    let src = r#"
package handlers

import (
    "context"
    "net/http"
    "github.com/ThreeDotsLabs/watermill/message"
)

type BillingClient struct{}

func (c *BillingClient) Charge(ctx context.Context) {
    http.NewRequest("POST", "https://api.billing.internal/v1/charge", nil)
}

func (c *BillingClient) Handle(ctx context.Context, cmd CreateInvoiceCommand) error {
    return nil
}

func Register(mux *http.ServeMux, router *message.Router) {
    mux.HandleFunc("DELETE /api/invoices/{id}", deleteInvoice)
    router.AddHandler("sync", "orders.created", sub, "invoices.issued", pub, handler)
}
"#;
    let delta = parse_typed_l4("internal/handlers/billing.go", src);
    assert!(
        delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => {
                ep.http_method == EndpointVerb::Delete && ep.route == "/api/invoices/{id}"
            }
            _ => false,
        }),
        "expected Go 1.22 net/http DELETE route; got {:?}",
        delta.nodes
    );
    assert!(has_typed_node(&delta, NodeKind::Message, "CreateInvoiceCommand"));
    assert!(has_typed_edge(&delta, RelationshipKind::HandlesCommand));
    assert!(has_typed_node(&delta, NodeKind::Topic, "orders.created"));
    assert!(has_typed_node(&delta, NodeKind::Topic, "invoices.issued"));

    // Outbound http.NewRequest("POST", ...) inside struct method must preserve POST verb and struct receiver in owner ID.
    assert!(
        has_typed_node(&delta, NodeKind::ExternalService, "api.billing.internal"),
        "expected outbound billing service; got {:?}",
        delta.nodes
    );
    assert!(
        delta.edges.iter().any(|e| {
            e.kind == RelationshipKind::ServiceCall
                && (e.from_id.contains("BillingClient") || e.from_id.contains("Charge"))
        }),
        "expected ServiceCall from BillingClient.Charge; got {:?}",
        delta.edges
    );
}

// ===========================================================================
// 2. Rust Real-Code Semantics
// ===========================================================================

#[test]
fn rust_axum_actix_tonic_graphql_diesel_and_test_mod_exclusion() {
    let src = r#"
use actix_web::{get, web, App};
use tonic;
use async_graphql::Object;

#[get("/api/users/{id}")]
async fn get_user() {}

#[tonic::async_trait]
impl OrdersService for OrdersImpl {
    async fn create_order(&self) {}
}

#[Object]
impl QueryRoot {
    async fn active_orders(&self) -> i32 { 0 }
}

diesel::table! {
    shipments (id) {
        id -> Int4,
    }
}

fn configure_routes() {
    App::new()
        .route("/healthz", web::get().to(health_check))
        .route("/metrics", web::post().to(push_metrics));
    // Standalone web::get().to without enclosing route must NOT collapse onto "/"
    let _orphan = web::get().to(orphan_handler);
}

#[cfg(test)]
mod tests {
    #[get("/should-not-appear")]
    async fn test_only_route() {}
}
"#;
    let delta = parse_typed_l4("src/service.rs", src);
    let routes: Vec<(EndpointProtocol, EndpointVerb, &str)> = delta
        .nodes
        .iter()
        .filter_map(|n| match &n.data {
            NodeData::Endpoint(ep) => Some((ep.protocol, ep.http_method, ep.route.as_str())),
            _ => None,
        })
        .collect();

    assert!(
        routes.contains(&(EndpointProtocol::Rest, EndpointVerb::Get, "/api/users/{id}")),
        "expected Actix #[get]; got {routes:?}"
    );
    assert!(
        routes.contains(&(EndpointProtocol::Rest, EndpointVerb::Get, "/healthz")),
        "expected Actix .route('/healthz', web::get().to(...)); got {routes:?}"
    );
    assert!(
        routes.contains(&(EndpointProtocol::Rest, EndpointVerb::Post, "/metrics")),
        "expected Actix .route('/metrics', web::post().to(...)); got {routes:?}"
    );
    assert!(
        !routes.iter().any(|(_, _, r)| *r == "/"),
        "standalone web::get().to(orphan) must NOT collapse to '/'; got {routes:?}"
    );
    assert!(
        routes.contains(&(EndpointProtocol::Grpc, EndpointVerb::Rpc, "/OrdersService/create_order")),
        "expected Tonic gRPC endpoint; got {routes:?}"
    );
    assert!(
        routes.contains(&(EndpointProtocol::GraphQl, EndpointVerb::Query, "/graphql/active_orders")),
        "expected async-graphql Query endpoint; got {routes:?}"
    );
    assert!(
        !routes.iter().any(|(_, _, r)| r.contains("should-not-appear")),
        "#[cfg(test)] mod routes must be skipped; got {routes:?}"
    );
    assert!(
        has_typed_node(&delta, NodeKind::Table, "shipments"),
        "expected Diesel table!(shipments); got {:?}",
        delta.nodes
    );
}

#[test]
fn rust_aws_sqs_sns_and_main_entrypoint() {
    let src = r#"
use aws_sdk_sqs::Client as SqsClient;
use aws_sdk_sns::Client as SnsClient;

async fn publish_events(sqs: &SqsClient, sns: &SnsClient) {
    let _ = sqs
        .send_message()
        .queue_url("https://sqs.us-east-1.amazonaws.com/123456789012/orders-queue")
        .send()
        .await;
    let _ = sns
        .publish()
        .topic_arn("arn:aws:sns:us-east-1:123456789012:order-alerts")
        .send()
        .await;
}

fn main() {}
"#;
    let delta = parse_typed_l4("src/main.rs", src);
    assert!(has_typed_node(&delta, NodeKind::EntryPoint, "main"));
    assert!(
        has_typed_node(&delta, NodeKind::Topic, "orders-queue"),
        "expected Rust AWS SQS topic; got {:?}",
        delta.nodes
    );
    assert!(
        has_typed_node(&delta, NodeKind::Topic, "order-alerts"),
        "expected Rust AWS SNS topic; got {:?}",
        delta.nodes
    );
}

// ===========================================================================
// 3. Perl, ColdFusion, Ruby & C++ Real-Code Semantics
// ===========================================================================

#[test]
fn perl_mojolicious_routes_and_dbi_heredoc_vs_bitshift() {
    let src = r#"
use DBI;
use Mojolicious::Lite;

get '/api/v1/items' => sub {
    my $mask = 1 << 4;
    my $sth = $dbh->prepare(<<'SQL');
SELECT id, title FROM catalog_items WHERE active = 1
SQL
    $sth->execute();
};
"#;
    let delta = parse_typed_l4("app.pl", src);
    assert!(
        delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => ep.http_method == EndpointVerb::Get && ep.route == "/api/v1/items",
            _ => false,
        }),
        "expected Perl Mojolicious GET route; got {:?}",
        delta.nodes
    );
    assert!(
        has_typed_node(&delta, NodeKind::Table, "catalog_items"),
        "expected Perl DBI heredoc table; got {:?}",
        delta.nodes
    );
}

#[test]
fn coldfusion_cfquery_cfstoredproc_and_cfhttp_preserve_file_path() {
    let src = r#"
<cfcomponent>
    <cffunction name="syncInvoices">
        <cfquery name="qInv" datasource="erp_db">
            SELECT id, total FROM invoices WHERE status = 'open'
        </cfquery>
        <cfstoredproc procedure="sp_sync_ledger" datasource="erp_db" />
        <cfhttp url="https://rates.vendor.io/v1/fx" method="GET" />
    </cffunction>
</cfcomponent>
"#;
    let delta = parse_typed_l4("services/Billing.cfc", src);
    assert!(has_typed_node(&delta, NodeKind::Table, "invoices"));
    assert!(has_typed_node(&delta, NodeKind::Procedure, "sp_sync_ledger"));
    assert!(has_typed_node(&delta, NodeKind::ExternalService, "rates.vendor.io"));

    let db = delta
        .nodes
        .iter()
        .find(|n| n.kind() == NodeKind::Database && n.name == "erp_db")
        .expect("cfml erp_db Database");
    assert_eq!(
        db.file_path.as_deref(),
        Some("services/Billing.cfc"),
        "ColdFusion Database node must carry file_path"
    );
}

#[test]
fn ruby_rails_sinatra_and_cpp_cmake_semantics() {
    let sinatra = r#"
require 'sinatra'

get '/api/ping' do
  'pong'
end

post '/api/orders' do
  'created'
end
"#;
    let rb_delta = parse_typed_l4("app.rb", sinatra);
    assert!(
        rb_delta.nodes.iter().any(|n| match &n.data {
            NodeData::Endpoint(ep) => ep.http_method == EndpointVerb::Get && ep.route == "/api/ping",
            _ => false,
        }),
        "expected Sinatra GET /api/ping; got {:?}",
        rb_delta.nodes
    );

    let cmake = r#"
cmake_minimum_required(VERSION 3.20)
project(OrderEngine)
find_package(Boost REQUIRED)
find_package(OpenSSL REQUIRED)
add_executable(order_engine src/main.cpp)
"#;
    let cm_pf = parse_full("CMakeLists.txt", cmake);
    assert!(
        cm_pf.nodes.iter().any(|n| n.kind == NodeKind::Package && n.name.eq_ignore_ascii_case("boost")),
        "expected CMake Boost Package; got {:?}",
        cm_pf.nodes
    );
}
