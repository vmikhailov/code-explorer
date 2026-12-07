    use super::*;
    use ce_parsers_shared::{LanguageParser, NodeKind, ParseContext, RelationshipKind};

    #[test]
    fn java_extracts_scopes_parameters_call_literals_and_is_test() {
        let src = r#"
package com.example.core;

public class OrderProcessor {
    public String process(Long orderId, String... tags) {
        if (orderId == null) {
            return "invalid";
        }
        for (String tag : tags) {
            System.out.println("processing");
        }
        try {
            int code = switch (tags.length) {
                case 0 -> 200;
                default -> 201;
            };
            logMetric("orders.count", code);
            db.execute(orderId, tags);
        } catch (IllegalArgumentException ex) {
            // intentionally ignored
        } catch (RuntimeException e) {
        }
        return "ok";
    }
}
"#;
        let ctx = ParseContext::new("src/main/java/com/example/OrderProcessor.java", src)
            .with_project("ws:p:orders:", "orders");
        let pf = JavaParser::new().parse(&ctx).expect("parse java");

        // Layer 3 parameter signals (materialized by Layer 5 SemanticArgumentPropagator)
        assert_eq!(pf.fn_params.len(), 2);
        assert!(pf.fn_params.iter().any(|p| p.name == "orderId" && p.data_type == "Long"));
        assert!(pf.fn_params.iter().any(|p| p.name == "tags"));

        // Scopes: branch, loop, try, switch, and two catch clauses
        let scopes: Vec<_> = pf.nodes.iter().filter(|n| n.kind == NodeKind::Scope).collect();
        assert!(scopes.iter().any(|s| s.name == "if"));
        assert!(scopes.iter().any(|s| s.name == "loop"));
        assert!(scopes.iter().any(|s| s.name == "try"));
        assert!(scopes.iter().any(|s| s.name == "switch"));

        let catches: Vec<_> = scopes
            .iter()
            .filter(|s| s.prop("scope_kind") == Some(&json!("catch")))
            .collect();
        assert_eq!(catches.len(), 2);
        assert!(catches.iter().any(|c| {
            c.prop("exception_type") == Some(&json!("IllegalArgumentException"))
                && c.prop("is_empty") == Some(&json!(true))
                && c.prop("has_comment") == Some(&json!(true))
        }));
        assert!(catches.iter().any(|c| {
            c.prop("exception_type") == Some(&json!("RuntimeException"))
                && c.prop("is_empty") == Some(&json!(true))
                && c.prop("has_comment") == Some(&json!(false))
        }));

        // CallLiteral
        let lits: Vec<_> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::CallLiteral)
            .collect();
        assert!(lits.iter().any(|l| l.name == "processing"));
        assert!(lits.iter().any(|l| l.name == "orders.count"));

        // Non-test file has is_test == false
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::File && n.prop("is_test") == Some(&json!(false))));
    }

    #[test]
    fn java_extracts_spring_mvc_jpa_kafka_and_scheduled() {
        let src = r#"
package com.example.orders;

import jakarta.persistence.Entity;
import jakarta.persistence.Table;
import org.springframework.data.jpa.repository.JpaRepository;
import org.springframework.data.jpa.repository.Query;
import org.springframework.kafka.annotation.KafkaListener;
import org.springframework.kafka.core.KafkaTemplate;
import org.springframework.scheduling.annotation.Scheduled;
import org.springframework.web.bind.annotation.*;

@Entity
@Table(name = "orders")
public class OrderEntity {
    private Long id;
}

public interface OrderRepository extends JpaRepository<OrderEntity, Long> {
    @Query("SELECT * FROM orders WHERE status = 'OPEN'")
    java.util.List<OrderEntity> findOpenOrders();
}

@RestController
@RequestMapping("/api/v1/orders")
public class OrderController {
    private KafkaTemplate<String, String> kafkaTemplate;

    @GetMapping("/{id}")
    public OrderEntity getOrder(@PathVariable Long id) {
        kafkaTemplate.send("order-events", "viewed");
        return null;
    }

    @KafkaListener(topics = "payment-completed")
    public void onPayment(String payload) {}

    @Scheduled(fixedRate = 60000)
    public void cleanupExpired() {}
}
"#;
        let ctx = ParseContext::new("src/main/java/com/example/orders/OrderController.java", src)
            .with_project("ws:p:orders:", "orders");
        let pf = JavaParser::new().parse(&ctx).expect("parse java");

        // JPA @Entity + @Table(name = "orders")
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "orders"));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::PersistedIn));

        // @Query -> Query node + ReadsFrom orders
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Query && n.name.contains("findOpenOrders")));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::ReadsFrom));

        // Spring MVC Endpoint
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /api/v1/orders/{id}"));

        // Kafka listener (Consumes) + producer (Publishes)
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "payment-completed"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "order-events"));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::Consumes));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::Publishes));

        // @Scheduled -> EntryPoint
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint && n.name == "SCHEDULED:cleanupExpired"));
    }

    #[test]
    fn java_extracts_feign_webclient_and_rest_clients() {
        let src = r#"
package com.example.clients;

import org.springframework.cloud.openfeign.FeignClient;
import org.springframework.web.reactive.function.client.WebClient;

@FeignClient(name = "billing-service", url = "https://billing.internal")
public interface BillingClient {
    String getInvoice(String id);
}

public class PaymentClient {
    private WebClient webClient;

    public String fetchPayment(String id) {
        return webClient.get().uri("https://payments.example.com/v1/charges").retrieve().toString();
    }
}
"#;
        let ctx = ParseContext::new("src/main/java/com/example/clients/PaymentClient.java", src)
            .with_project("ws:p:clients:", "clients");
        let pf = JavaParser::new().parse(&ctx).expect("parse java");

        let ext_nodes: Vec<_> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::ExternalService)
            .collect();
        assert!(
            ext_nodes.iter().any(|n| n.name == "billing-service"),
            "expected FeignClient ExternalService, got: {ext_nodes:?}"
        );
        assert!(
            ext_nodes.iter().any(|n| n.name == "payments.example.com"),
            "expected WebClient ExternalService, got: {ext_nodes:?}"
        );
    }

    #[test]
    fn java_extracts_jdbc_redis_and_jooq_semantics() {
        let src = r#"
package com.example.data;

import org.springframework.jdbc.core.JdbcTemplate;
import org.springframework.data.redis.core.RedisTemplate;
import org.jooq.DSLContext;

public class DataAccessService {
    private JdbcTemplate jdbcTemplate;
    private RedisTemplate<String, String> redisTemplate;
    private DSLContext dsl;

    public void runAll() {
        jdbcTemplate.queryForList("SELECT id FROM accounts WHERE active = 1");
        jdbcTemplate.update("UPDATE accounts SET active = 0 WHERE id = 1");
        redisTemplate.opsForValue();
        dsl.selectFrom("invoices");
    }
}
"#;
        let ctx = ParseContext::new("src/main/java/com/example/data/DataAccessService.java", src)
            .with_project("ws:p:data:", "data");
        let pf = JavaParser::new().parse(&ctx).expect("parse java");

        // JDBC SQL extraction -> accounts table with ReadsFrom & WritesTo
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "accounts"));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::ReadsFrom));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::WritesTo));

        // Redis Database node
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "redis"));

        // jOOQ Database + Query node
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "jooq-db"));
    }

    #[test]
    fn java_extracts_micronaut_vertx_graphql_and_messaging_listeners() {
        let src = r#"
package com.example.poly;

import io.micronaut.http.annotation.*;
import io.vertx.ext.web.Router;
import org.springframework.amqp.rabbit.annotation.RabbitListener;
import org.springframework.jms.annotation.JmsListener;
import io.awspring.cloud.sqs.annotation.SqsListener;
import org.springframework.graphql.data.method.annotation.QueryMapping;
import org.junit.jupiter.api.Test;

@Controller("/v2/items")
public class ItemResource {
    @Get("/{id}")
    public String getItem(String id) { return id; }

    @Delete("/{id}")
    public void deleteItem(String id) {}

    @QueryMapping
    public String itemById(String id) { return id; }

    @RabbitListener(queues = "item.created")
    public void onRabbit(String msg) {}

    @JmsListener(destination = "item.audit")
    public void onJms(String msg) {}

    @SqsListener("item-notifications")
    public void onSqs(String msg) {}

    public void registerVertx(Router router) {
        router.get("/health", ctx -> {});
    }

    @Test
    public void testSomething() {}
}
"#;
        let ctx = ParseContext::new("src/main/java/com/example/poly/ItemResource.java", src)
            .with_project("ws:p:poly:", "poly");
        let pf = JavaParser::new().parse(&ctx).expect("parse java");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET /v2/items/{id}"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "DELETE /v2/items/{id}"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "QUERY itemById"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint && n.name == "GET:/health"));

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "item.created"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "item.audit"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Topic && n.name == "item-notifications"));

        assert!(pf.nodes.iter().any(|n| {
            n.kind == NodeKind::Function
                && n.name == "testSomething"
                && n.prop("is_test") == Some(&json!(true))
        }));
    }

    #[test]
    fn java_registry_has_comprehensive_library_coverage() {
        let reg = java_extension_registry();
        assert!(
            reg.len() >= 35,
            "expected >= 35 Java library extensions, got {}",
            reg.len()
        );
    }
