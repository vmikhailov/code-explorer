    use super::*;

    #[test]
    fn rust_extracts_scopes_parameters_call_literals_and_is_test() {
        let src = r#"
pub fn process_orders(user_id: u64, limit: usize) -> usize {
    let mut count = 0;
    if user_id > 0 {
        for i in 0..limit {
            match i {
                0 => log_info("zero"),
                _ => {
                    count += compute(i, 42);
                }
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_process_orders() {
        assert_eq!(process_orders(1, 2), 2);
    }
}
"#;
        let ctx = ParseContext::new("src/orders.rs", src).with_project("ws:p:app:", "app");
        let pf = RustParser::new().parse(&ctx).expect("parse rust");

        // File is not a test file
        let file_node = pf.nodes.iter().find(|n| n.kind == NodeKind::File).unwrap();
        assert_eq!(file_node.prop("is_test"), Some(&json!(false)));

        // Plain Rust functions do not emit noisy Parameter nodes (only web extractors do, matching C#)
        let params: Vec<&str> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Parameter)
            .map(|n| n.name.as_str())
            .collect();
        assert!(params.is_empty(), "expected no non-web params, got: {params:?}");

        // Scopes: branch (if), loop (for), match
        let scope_kinds: Vec<&str> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Scope)
            .map(|n| n.name.as_str())
            .collect();
        assert!(scope_kinds.contains(&"if"), "scopes: {scope_kinds:?}");
        assert!(scope_kinds.contains(&"loop"), "scopes: {scope_kinds:?}");
        assert!(scope_kinds.contains(&"switch"), "scopes: {scope_kinds:?}");

        // CallLiterals: string "zero" emitted; numeric 42 not emitted (matching C# ce1)
        let literals: Vec<&str> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::CallLiteral)
            .map(|n| n.name.as_str())
            .collect();
        assert!(literals.contains(&"zero"), "literals: {literals:?}");
        assert!(!literals.contains(&"42"), "literals: {literals:?}");

        // `#[test]` inside `#[cfg(test)] mod tests` is marked is_test = true
        let test_fn = pf
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "test_process_orders")
            .expect("test fn");
        assert_eq!(test_fn.prop("is_test"), Some(&json!(true)));

        // Production function is_test = false
        let prod_fn = pf
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "process_orders")
            .expect("prod fn");
        assert_eq!(prod_fn.prop("is_test"), Some(&json!(false)));
    }

    #[test]
    fn rust_extracts_axum_actix_and_tonic_grpc() {
        let src = r#"
use axum::{Router, routing::{get, post}};
use actix_web::{get as actix_get, web};
use tonic::{Request, Response, Status};

pub fn build_router() -> Router {
    Router::new()
        .nest("/api/v1", Router::new()
            .route("/users", get(list_users).post(create_user))
        )
        .route("/health", get(health_check))
}

#[actix_web::get("/actix/items")]
async fn actix_items() -> &'static str { "ok" }

pub fn configure_actix(cfg: &mut web::ServiceConfig) {
    cfg.route("/actix/orders", web::post().to(create_order));
}

#[tonic::async_trait]
impl Greeter for MyGreeter {
    async fn say_hello(&self, req: Request<HelloRequest>) -> Result<Response<HelloReply>, Status> {
        let _client = GreeterClient::connect("http://[::1]:50051").await?;
        Ok(Response::new(HelloReply {}))
    }
}
"#;
        let ctx = ParseContext::new("src/server.rs", src).with_project("ws:p:srv:", "srv");
        let pf = RustParser::new().parse(&ctx).expect("parse rust");

        let endpoints: Vec<&str> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            endpoints.contains(&"GET /api/v1/users"),
            "endpoints: {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"POST /api/v1/users"),
            "endpoints: {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"GET /health"),
            "endpoints: {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"GET /actix/items"),
            "endpoints: {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"POST /actix/orders"),
            "endpoints: {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"RPC:/Greeter/say_hello"),
            "endpoints: {endpoints:?}"
        );

        // Tonic client ExternalService
        assert!(
            pf.nodes
                .iter()
                .any(|n| n.kind == NodeKind::ExternalService
                    && n.prop("protocol") == Some(&json!("gRPC"))),
            "expected gRPC ExternalService node"
        );
    }

    #[test]
    fn rust_extracts_sqlx_seaorm_diesel_and_redis() {
        let src = r#"
use sqlx::PgPool;
use sea_orm::entity::prelude::*;
use diesel::prelude::*;
use redis::Commands;

diesel::table! {
    invoices (id) {
        id -> Int4,
        total -> Int8,
    }
}

#[derive(Clone, Debug, DeriveEntityModel)]
#[sea_orm(table_name = "customers")]
pub struct Model {
    pub id: i32,
}

#[derive(Queryable)]
#[diesel(table_name = shipments)]
pub struct Shipment {
    pub id: i32,
}

pub async fn load_data(pool: &PgPool, redis_con: &mut redis::Connection) {
    let _ = sqlx::query!("SELECT id, email FROM accounts WHERE active = true")
        .fetch_all(pool)
        .await;
    let _: String = redis_con.hget("sessions", "abc").unwrap();
}
"#;
        let ctx = ParseContext::new("src/db.rs", src).with_project("ws:p:db:", "db");
        let pf = RustParser::new().parse(&ctx).expect("parse rust");

        let tables: Vec<&str> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Table)
            .map(|n| n.name.as_str())
            .collect();
        assert!(tables.contains(&"invoices"), "tables: {tables:?}");
        assert!(tables.contains(&"customers"), "tables: {tables:?}");
        assert!(tables.contains(&"shipments"), "tables: {tables:?}");
        assert!(tables.contains(&"accounts"), "tables: {tables:?}");

        // Redis Database node
        assert!(
            pf.nodes
                .iter()
                .any(|n| n.kind == NodeKind::Database && n.prop("engine") == Some(&json!("Redis"))),
            "expected Redis Database node"
        );
    }

    #[test]
    fn rust_extracts_reqwest_rdkafka_lapin_clap_and_tokio() {
        let src = r#"
use reqwest;
use rdkafka::producer::FutureRecord;
use rdkafka::consumer::Consumer;
use lapin::Channel;
use clap::Parser;

#[derive(Parser)]
pub struct CliArgs {
    pub port: u16,
}

pub async fn run_pipeline(consumer: &StreamConsumer, channel: &Channel) {
    let _ = reqwest::get("https://api.stripe.com/v1/charges").await;
    let _rec = FutureRecord::to("order-events").payload("ok");
    consumer.subscribe(&["payment-events"]).unwrap();
    let _ = channel.basic_publish("", "email-queue", Default::default(), b"hi", Default::default()).await;
    let _ = channel.basic_consume("audit-queue", "tag", Default::default(), Default::default()).await;
    tokio::spawn(async move {
        println!("worker");
    });
}
"#;
        let ctx = ParseContext::new("src/worker.rs", src).with_project("ws:p:wk:", "wk");
        let pf = RustParser::new().parse(&ctx).expect("parse rust");

        // Reqwest ExternalService
        assert!(
            pf.nodes
                .iter()
                .any(|n| n.kind == NodeKind::ExternalService && n.name == "api.stripe.com"),
            "expected api.stripe.com ExternalService"
        );

        // Kafka + RabbitMQ topics
        let topics: Vec<&str> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Topic)
            .map(|n| n.name.as_str())
            .collect();
        assert!(topics.contains(&"order-events"), "topics: {topics:?}");
        assert!(topics.contains(&"payment-events"), "topics: {topics:?}");
        assert!(topics.contains(&"email-queue"), "topics: {topics:?}");
        assert!(topics.contains(&"audit-queue"), "topics: {topics:?}");

        // Clap CLI EntryPoint + tokio::spawn EntryPoint
        let entrypoints: Vec<&str> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::EntryPoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            entrypoints.contains(&"cli:CliArgs"),
            "entrypoints: {entrypoints:?}"
        );
        assert!(
            entrypoints.contains(&"tokio::spawn"),
            "entrypoints: {entrypoints:?}"
        );

        // Extension registry sanity check
        assert!(
            libraries::rust_extension_registry().len() >= 25,
            "expected >= 25 Rust library extensions"
        );
    }
