    use super::*;

    #[test]
    fn python_extracts_scopes_parameters_call_literals_members_and_is_test() {
        let src = r#"
class OrderConfig:
    MAX_RETRIES: int = 3
    config_endpoint = "/v1/orders"

def process_orders(items: list[str], limit: int = 10) -> bool:
    for item in items:
        with open_conn(item) as conn:
            try:
                if len(item) > 0:
                    conn.send("hello", 42, limit)
            except ValueError as err:
                pass
                # intentionally ignored
            except RuntimeError:
                log_error("failed")
            finally:
                conn.close()
    return True
"#;
        let ctx = ParseContext::new("app/orders.py", src).with_project("ws:p:app:", "app");
        let parsed = PythonParser::new().parse(&ctx).expect("parse python");

        // Class constants & config fields -> Member nodes (matching C# RawVariables semantics)
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Member
                    && n.name == "MAX_RETRIES"
                    && n.prop("is_constant") == Some(&json!(true))),
            "expected constant Member MAX_RETRIES"
        );
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Member && n.name == "config_endpoint"),
            "expected config Member config_endpoint"
        );

        // Layer 3 parameter signals (materialized by Layer 5 SemanticArgumentPropagator)
        assert!(parsed.fn_params.iter().any(|p| p.name == "items" && p.data_type == "list[str]"));
        assert!(parsed.fn_params.iter().any(|p| p.name == "limit" && p.data_type == "int"));

        // Scopes: loop, with, try, branch, except (empty + comment + exception_type), finally
        let scopes: Vec<&ExtractedNode> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Scope)
            .collect();
        assert!(scopes.iter().any(|s| s.name == "loop"));
        assert!(scopes.iter().any(|s| s.name == "using"));
        assert!(scopes.iter().any(|s| s.name == "try"));
        assert!(scopes.iter().any(|s| s.name == "if"));
        assert!(scopes.iter().any(|s| s.name == "finally"));
        assert!(
            scopes.iter().any(|s| s.prop("scope_kind") == Some(&json!("catch"))
                && s.prop("is_empty") == Some(&json!(true))
                && s.prop("has_comment") == Some(&json!(true))
                && s.prop("exception_type") == Some(&json!("ValueError"))),
            "expected empty commented ValueError except scope, got: {scopes:?}"
        );
        assert!(
            scopes.iter().any(|s| s.prop("scope_kind") == Some(&json!("catch"))
                && s.prop("is_empty") == Some(&json!(false))
                && s.prop("exception_type") == Some(&json!("RuntimeError"))),
            "expected non-empty RuntimeError except scope"
        );

        // CallLiterals
        let lits: Vec<&ExtractedNode> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::CallLiteral)
            .collect();
        assert!(lits.iter().any(|l| l.name == "hello"));
        assert!(!lits.iter().any(|l| l.name == "42"));

        // is_test detection for test_*.py
        let test_ctx =
            ParseContext::new("tests/test_orders.py", "def test_ok(): pass\n").with_project("ws:p:app:", "app");
        let test_parsed = PythonParser::new().parse(&test_ctx).expect("parse test py");
        assert!(test_parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::File && n.prop("is_test") == Some(&json!(true))));
        assert!(test_parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Function && n.prop("is_test") == Some(&json!(true))));
    }

    #[test]
    fn python_extracts_fastapi_django_and_sqlalchemy_models_and_queries() {
        let src = r#"
from fastapi import APIRouter
from sqlalchemy import text
from sqlalchemy.orm import DeclarativeBase
from django.urls import path
from django.db import models

router = APIRouter(prefix="/api/v2")

class Base(DeclarativeBase):
    pass

class User(Base):
    __tablename__ = "users"
    id: int

class Invoice(models.Model):
    amount: float
    class Meta:
        db_table = "billing_invoices"

@router.get("/users")
async def get_users(session):
    return session.execute(text("SELECT id, email FROM users WHERE active = 1"))

urlpatterns = [
    path("invoices/", list_invoices),
]
"#;
        let ctx = ParseContext::new("app/api.py", src).with_project("ws:p:app:", "app");
        let parsed = PythonParser::new().parse(&ctx).expect("parse python");

        let endpoints: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            endpoints.contains(&"GET /api/v2/users"),
            "expected FastAPI prefixed route, got: {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"GET /invoices"),
            "expected Django path route, got: {endpoints:?}"
        );

        let tables: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Table)
            .map(|n| n.name.as_str())
            .collect();
        assert!(tables.contains(&"users"), "tables: {tables:?}");
        assert!(tables.contains(&"billing_invoices"), "tables: {tables:?}");

        assert!(
            parsed.nodes.iter().any(|n| n.kind == NodeKind::Query),
            "expected SQLAlchemy Query node"
        );
        assert!(
            parsed
                .edges
                .iter()
                .any(|e| e.kind == RelationshipKind::PersistedIn),
            "expected PERSISTED_IN edge"
        );
        assert!(
            parsed
                .edges
                .iter()
                .any(|e| e.kind == RelationshipKind::ReadsFrom),
            "expected READS_FROM edge from SQL SELECT"
        );
    }

    #[test]
    fn python_extracts_celery_redis_and_kafka_messaging() {
        let src = r#"
from celery import Celery, shared_task
import redis
from confluent_kafka import Producer

app = Celery("worker")
r = redis.Redis()
producer = Producer({})

@app.task(name="emails.send_welcome")
def send_welcome(user_id: int):
    r.set("welcome:sent", "1")
    r.publish("notifications", "sent")
    producer.produce("user-events", b"welcome")

@shared_task
def trigger_all():
    send_welcome.delay(42)
    app.send_task("emails.digest")
"#;
        let ctx = ParseContext::new("app/tasks.py", src).with_project("ws:p:app:", "app");
        let parsed = PythonParser::new().parse(&ctx).expect("parse python");

        let entrypoints: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::EntryPoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            entrypoints.contains(&"Task:emails.send_welcome"),
            "entrypoints: {entrypoints:?}"
        );
        assert!(
            entrypoints.contains(&"Task:trigger_all"),
            "entrypoints: {entrypoints:?}"
        );

        let topics: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Topic)
            .map(|n| n.name.as_str())
            .collect();
        assert!(topics.contains(&"emails.send_welcome"), "topics: {topics:?}");
        assert!(topics.contains(&"send_welcome"), "topics: {topics:?}");
        assert!(topics.contains(&"emails.digest"), "topics: {topics:?}");
        assert!(topics.contains(&"notifications"), "topics: {topics:?}");
        assert!(topics.contains(&"user-events"), "topics: {topics:?}");

        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Database && n.name == "redis"),
            "expected Redis Database node"
        );
        assert!(parsed.edges.iter().any(|e| e.kind == RelationshipKind::Consumes));
        assert!(parsed.edges.iter().any(|e| e.kind == RelationshipKind::Publishes));
    }

    #[test]
    fn python_extracts_httpx_and_requests_outbound_calls() {
        let src = r#"
import httpx
import requests

def sync_external():
    resp1 = requests.get("https://billing.internal/v1/charges")
    resp2 = httpx.post("https://notify.internal/v1/send")
    return resp1, resp2
"#;
        let ctx = ParseContext::new("app/clients.py", src).with_project("ws:p:app:", "app");
        let parsed = PythonParser::new().parse(&ctx).expect("parse python");

        let ext_svcs: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::ExternalService)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            ext_svcs.contains(&"billing.internal"),
            "expected billing.internal, got: {ext_svcs:?}"
        );
        assert!(
            ext_svcs.contains(&"notify.internal"),
            "expected notify.internal, got: {ext_svcs:?}"
        );
    }

    #[test]
    fn python_extracts_boto3_gcp_and_cli_extensions() {
        let src = r#"
import boto3
from google.cloud import pubsub_v1, bigquery
import typer

cli = typer.Typer()

@cli.command()
def sync_cloud():
    s3_client = boto3.client("s3")
    s3_client.put_object("my-bucket", "key")
    sqs_client = boto3.client("sqs")
    sqs_client.send_message("orders-queue")
    publisher = pubsub_v1.PublisherClient()
    publisher.publish("projects/demo/topics/events")
    bq_client = bigquery.Client()
    bq_client.query("SELECT count(*) FROM analytics_events")
"#;
        let ctx = ParseContext::new("app/cloud.py", src).with_project("ws:p:app:", "app");
        let parsed = PythonParser::new().parse(&ctx).expect("parse python");

        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::EntryPoint && n.name == "cli:sync_cloud"),
            "expected Typer CLI EntryPoint"
        );
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Database && n.name == "aws:s3"),
            "expected AWS S3 Database node"
        );
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Query),
            "expected BigQuery Query node"
        );
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Topic && n.name == "orders-queue"),
            "expected SQS Topic node"
        );
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Topic && n.name == "projects/demo/topics/events"),
            "expected GCP Pub/Sub Topic node"
        );
        assert!(
            parsed
                .nodes
                .iter()
                .any(|n| n.kind == NodeKind::Table && n.name == "analytics_events"),
            "expected BigQuery SQL Table node"
        );
    }
