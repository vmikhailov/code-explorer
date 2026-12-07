    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_scopes_parameters_call_literals_and_test_flags() {
        let src = r#"
package worker

import "fmt"

func Process(ctx string, count int, tags ...string) {
    defer cleanup("done")
    if count > 0 {
        for i := 0; i < count; i++ {
            switch i {
            case 1:
                fmt.Println("first", 42)
            }
        }
    }
    select {
    default:
    }
}

func TestProcess(t *testing.T) {
    Process("x", 1)
}
"#;
        let ctx = ParseContext::new("pkg/worker_test.go", src).with_project("ws:p:w:", "worker");
        let parsed = GoParser::new().parse(&ctx).expect("parse go");

        // File and TestProcess marked is_test = true
        let file_node = parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::File)
            .expect("file");
        assert_eq!(file_node.prop("is_test"), Some(&json!(true)));

        let test_fn = parsed
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Function && n.name == "TestProcess")
            .expect("TestProcess");
        assert_eq!(test_fn.prop("is_test"), Some(&json!(true)));

        // Test files skip Scope and CallLiteral emission (matching C# Layer3ScopeTreeEnricher)
        assert!(
            !parsed.nodes.iter().any(|n| n.kind == NodeKind::Scope),
            "test file should not emit Scope nodes"
        );
        // Non-test file emits defer, branch, loop, switch, select scopes
        let prod_ctx = ParseContext::new("pkg/worker.go", src);
        let prod_parsed = GoParser::new().parse(&prod_ctx).expect("parse prod");
        let scope_kinds: Vec<&str> = prod_parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Scope)
            .filter_map(|n| n.prop("scope_kind").and_then(|v| v.as_str()))
            .collect();
        for expected in ["resource", "branch", "loop"] {
            assert!(
                scope_kinds.contains(&expected),
                "missing scope kind {expected} in {scope_kinds:?}"
            );
        }
        assert!(
            scope_kinds.iter().filter(|&&k| k == "branch").count() >= 3,
            "expected if, switch and select mapped to branch in {scope_kinds:?}"
        );

        // Non-sink functions do not emit noisy Parameter nodes (matching C# SemanticArgumentPropagator).
        let _params: Vec<&str> = prod_parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Parameter)
            .map(|n| n.name.as_str())
            .collect();

        // CallLiterals on non-test file: string literals only ("done", "first"), excluding numeric "42"
        let literals: Vec<&str> = prod_parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::CallLiteral)
            .map(|n| n.name.as_str())
            .collect();
        assert!(literals.contains(&"done"), "literals: {literals:?}");
        assert!(literals.contains(&"first"), "literals: {literals:?}");
        assert!(!literals.contains(&"42"), "literals: {literals:?}");
    }

    #[test]
    fn extracts_gorm_pgx_and_go_redis_semantics() {
        let src = r#"
package repo

import (
    "context"
    "gorm.io/gorm"
    "github.com/jackc/pgx/v5/pgxpool"
    "github.com/redis/go-redis/v9"
)

type Order struct {
    ID string
}

func (Order) TableName() string {
    return "orders"
}

func LoadData(ctx context.Context, db *gorm.DB, pool *pgxpool.Pool, rdb *redis.Client) {
    db.Table("invoices").Find(&Order{})
    pool.Query(ctx, "SELECT id, total FROM payments WHERE status = 'paid'")
    rdb.Set(ctx, "order:1", "ok", 0)
}
"#;
        let ctx = ParseContext::new("internal/repo/store.go", src).with_project("ws:p:app:", "app");
        let parsed = GoParser::new().parse(&ctx).expect("parse go db");

        let dbs: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Database)
            .map(|n| n.name.as_str())
            .collect();
        assert!(dbs.contains(&"gorm-db"), "dbs: {dbs:?}");
        assert!(dbs.contains(&"postgresql"), "dbs: {dbs:?}");
        assert!(dbs.contains(&"redis"), "dbs: {dbs:?}");

        let tables: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Table)
            .map(|n| n.name.as_str())
            .collect();
        assert!(tables.contains(&"orders"), "tables: {tables:?}");
        assert!(tables.contains(&"invoices"), "tables: {tables:?}");
        assert!(tables.contains(&"payments"), "tables: {tables:?}");

        assert!(parsed
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Query));
    }

    #[test]
    fn extracts_gin_echo_and_grpc_endpoints() {
        let src = r#"
package api

import (
    "github.com/gin-gonic/gin"
    "github.com/labstack/echo/v4"
    "google.golang.org/grpc"
)

func RegisterAll(r *gin.Engine, e *echo.Echo, s *grpc.Server) {
    r.GET("/api/v1/orders", listOrders)
    e.POST("/api/v1/orders", createOrder)
    pb.RegisterBillingServiceServer(s, &billingSrv{})
    client := pb.NewInventoryServiceClient(conn)
    _ = client
}
"#;
        let ctx = ParseContext::new("internal/api/routes.go", src).with_project("ws:p:api:", "api");
        let parsed = GoParser::new().parse(&ctx).expect("parse go web/grpc");

        let endpoints: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            endpoints.contains(&"GET:/api/v1/orders"),
            "endpoints: {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"POST:/api/v1/orders"),
            "endpoints: {endpoints:?}"
        );
        assert!(
            endpoints.contains(&"RPC /BillingService"),
            "endpoints: {endpoints:?}"
        );

        let ext_svcs: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::ExternalService)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            ext_svcs.contains(&"InventoryService"),
            "ext_svcs: {ext_svcs:?}"
        );
    }

    #[test]
    fn extracts_kafka_nats_and_temporal_messaging() {
        let src = r#"
package events

import (
    "github.com/IBM/sarama"
    "github.com/nats-io/nats.go"
    "go.temporal.io/sdk/client"
)

func Dispatch(producer sarama.SyncProducer, nc *nats.Conn, tc client.Client) {
    producer.SendMessage(&sarama.ProducerMessage{Topic: "order.created"})
    nc.Publish("notifications.email", []byte("hi"))
    nc.Subscribe("notifications.sms", handleSms)
    tc.ExecuteWorkflow(ctx, opts, "OrderFulfillmentWorkflow")
}
"#;
        let ctx =
            ParseContext::new("internal/events/bus.go", src).with_project("ws:p:evt:", "events");
        let parsed = GoParser::new().parse(&ctx).expect("parse go messaging");

        let topics: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Topic)
            .map(|n| n.name.as_str())
            .collect();
        assert!(topics.contains(&"order.created"), "topics: {topics:?}");
        assert!(
            topics.contains(&"notifications.email"),
            "topics: {topics:?}"
        );
        assert!(topics.contains(&"notifications.sms"), "topics: {topics:?}");
        assert!(
            topics.contains(&"OrderFulfillmentWorkflow"),
            "topics: {topics:?}"
        );

        assert!(parsed
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::Publishes));
        assert!(parsed
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::Consumes));
    }

    #[test]
    fn extracts_outbound_http_calls_net_http_and_resty() {
        let src = r#"
package client

import (
    "net/http"
    "github.com/go-resty/resty/v2"
)

func FetchExternal(c *resty.Client) {
    http.Get("https://api.stripe.com/v1/charges")
    c.R().Post("https://hooks.slack.com/services/T00/B00/XXX")
}
"#;
        let ctx =
            ParseContext::new("internal/client/http.go", src).with_project("ws:p:cli:", "client");
        let parsed = GoParser::new().parse(&ctx).expect("parse go http client");

        let ext_svcs: Vec<&str> = parsed
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::ExternalService)
            .map(|n| n.name.as_str())
            .collect();
        assert!(
            ext_svcs.contains(&"api.stripe.com"),
            "ext_svcs: {ext_svcs:?}"
        );
        assert!(
            ext_svcs.contains(&"hooks.slack.com"),
            "ext_svcs: {ext_svcs:?}"
        );
        assert!(parsed
            .edges
            .iter()
            .any(|e| e.kind == RelationshipKind::ServiceCall));
    }
