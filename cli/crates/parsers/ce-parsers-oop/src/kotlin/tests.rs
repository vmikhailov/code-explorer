    use super::*;

    fn parse_kt(path: &str, src: &str) -> ParsedFile {
        KotlinParser::new()
            .parse(&ParseContext::new(path, src))
            .expect("kotlin parse succeeded")
    }

    #[test]
    fn kotlin_extracts_scopes_parameters_call_literals_and_is_test() {
        let src = r#"
package com.example.service

class OrderProcessor {
    fun process(orderId: String, retries: Int) {
        try {
            if (retries > 0) {
                for (i in 0..retries) {
                    when (i) {
                        0 -> logger.info("starting order")
                        else -> retryOrder(orderId, 42)
                    }
                }
            }
        } catch (ex: IllegalStateException) {
            // intentionally ignored
        } catch (e: RuntimeException) {
        }
    }
}
"#;
        let pf = parse_kt("src/main/kotlin/OrderProcessor.kt", src);

        // Parameters
        let params: Vec<_> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Parameter)
            .collect();
        assert_eq!(params.len(), 2);
        assert!(params.iter().any(|p| p.name == "orderId"));
        assert!(params.iter().any(|p| p.name == "retries"));

        // Scopes: try, 2x catch, branch, loop, switch
        let scopes: Vec<_> = pf.nodes.iter().filter(|n| n.kind == NodeKind::Scope).collect();
        assert!(scopes.iter().any(|s| s.name == "try"));
        assert!(scopes.iter().any(|s| s.name == "if"));
        assert!(scopes.iter().any(|s| s.name == "loop"));
        assert!(scopes.iter().any(|s| s.name == "switch"));

        let catches: Vec<_> = scopes
            .iter()
            .filter(|s| s.prop("scope_kind") == Some(&json!("catch")))
            .collect();
        assert_eq!(catches.len(), 2);
        assert!(catches.iter().any(|c| {
            c.prop("is_empty") == Some(&json!(true))
                && c.prop("has_comment") == Some(&json!(true))
                && c.prop("exception_type") == Some(&json!("IllegalStateException"))
        }));
        assert!(catches.iter().any(|c| {
            c.prop("is_empty") == Some(&json!(true))
                && c.prop("has_comment") == Some(&json!(false))
                && c.prop("exception_type") == Some(&json!("RuntimeException"))
        }));

        // CallLiterals
        let lits: Vec<_> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::CallLiteral)
            .collect();
        assert!(lits.iter().any(|l| l.name == "starting order" && l.prop("role") == Some(&json!("Logging"))));
        assert!(lits.iter().any(|l| l.name == "42" && l.prop("literal_kind") == Some(&json!("number"))));

        // is_test detection for test file path
        let test_pf = parse_kt(
            "src/test/kotlin/OrderProcessorTest.kt",
            "class OrderProcessorTest { @Test fun checks() {} }",
        );
        let file_node = test_pf.nodes.iter().find(|n| n.kind == NodeKind::File).unwrap();
        assert_eq!(file_node.prop("is_test"), Some(&json!(true)));
    }

    #[test]
    fn kotlin_extracts_ktor_routing_and_nested_routes() {
        let src = r#"
package com.example.web

import io.ktor.server.application.*
import io.ktor.server.routing.*

fun Application.configureRouting() {
    routing {
        get("/health") {
            call.respondText("ok")
        }
        route("/api/v1") {
            get("/users") {
                listUsers()
            }
            post("/users") {
                createUser()
            }
            webSocket("/events") {
                streamEvents()
            }
        }
    }
}
"#;
        let pf = parse_kt("src/main/kotlin/Routing.kt", src);
        let eps: Vec<_> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(eps.contains(&"GET /health"), "eps={eps:?}");
        assert!(eps.contains(&"GET /api/v1/users"), "eps={eps:?}");
        assert!(eps.contains(&"POST /api/v1/users"), "eps={eps:?}");
        assert!(eps.contains(&"WS /api/v1/events"), "eps={eps:?}");
    }

    #[test]
    fn kotlin_extracts_spring_boot_controllers_and_kafka_rabbit_listeners() {
        let src = r#"
package com.example.api

import org.springframework.web.bind.annotation.*
import org.springframework.kafka.annotation.KafkaListener
import org.springframework.amqp.rabbit.annotation.RabbitListener

@RestController
@RequestMapping("/api/orders")
class OrderController {
    @GetMapping("/{id}")
    fun getOrder(id: String): String = id

    @PostMapping
    fun createOrder(body: String): String = body

    @KafkaListener(topics = ["orders.created"])
    fun onOrderCreated(payload: String) {}

    @RabbitListener(queues = ["billing.events"])
    fun onBillingEvent(payload: String) {}
}
"#;
        let pf = parse_kt("src/main/kotlin/OrderController.kt", src);
        let eps: Vec<_> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(eps.contains(&"GET /api/orders/{id}"), "eps={eps:?}");
        assert!(eps.contains(&"POST /api/orders"), "eps={eps:?}");

        let topics: Vec<_> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Topic)
            .map(|n| (n.name.as_str(), n.prop("broker").and_then(|v| v.as_str())))
            .collect();
        assert!(topics.contains(&("orders.created", Some("kafka"))), "topics={topics:?}");
        assert!(topics.contains(&("billing.events", Some("rabbitmq"))), "topics={topics:?}");
    }

    #[test]
    fn kotlin_extracts_exposed_tables_and_crud_operations() {
        let src = r#"
package com.example.db

import org.jetbrains.exposed.sql.*

object Users : Table("users") {
    val id = integer("id")
    val email = varchar("email", 255)
}

class UserDao {
    fun allUsers() {
        Users.selectAll()
    }
    fun addUser() {
        Users.insert {}
    }
}
"#;
        let pf = parse_kt("src/main/kotlin/Users.kt", src);
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "users"));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::PersistedIn));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::ReadsFrom));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::WritesTo));
    }

    #[test]
    fn kotlin_extracts_room_entity_dao_query_and_retrofit_client() {
        let src = r#"
package com.example.android

import androidx.room.*
import retrofit2.http.GET
import retrofit2.http.POST

@Entity(tableName = "notes")
data class NoteEntity(val id: Long, val title: String)

@Dao
interface NoteDao {
    @Query("SELECT * FROM notes WHERE id = :id")
    fun findById(id: Long): NoteEntity?

    @Insert
    fun insertNote(note: NoteEntity)
}

interface NoteApi {
    @GET("/v1/notes")
    suspend fun fetchNotes(): List<NoteEntity>

    @POST("/v1/notes")
    suspend fun pushNote(note: NoteEntity)
}
"#;
        let pf = parse_kt("src/main/kotlin/Notes.kt", src);
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "notes"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Query));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::ReadsFrom));
        assert!(pf.edges.iter().any(|e| e.kind == RelationshipKind::WritesTo));

        let ext_calls: Vec<_> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::ExternalService)
            .collect();
        assert!(!ext_calls.is_empty(), "expected Retrofit ExternalService calls");
    }

    #[test]
    fn kotlin_extracts_koin_hilt_and_library_registry_calls() {
        let src = r#"
package com.example.di

import org.koin.dsl.module
import io.ktor.client.HttpClient
import io.ktor.client.request.get
import org.springframework.data.redis.core.RedisTemplate

val appModule = module {
    single { UserRepository() }
    singleOf(::OrderService)
}

class SyncWorker(
    private val httpClient: HttpClient,
    private val redisTemplate: RedisTemplate<String, String>
) {
    suspend fun sync() {
        httpClient.get("https://api.partner.example/v2/items")
        redisTemplate.set("sync:last", "ok")
    }
}
"#;
        let pf = parse_kt("src/main/kotlin/AppModule.kt", src);
        assert!(pf
            .unresolved_refs
            .iter()
            .any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "OrderService"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("api.partner.example")));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "redis"));

        // Verify registry covers all Kotlin library extensions
        assert!(kotlin_extension_registry().len() >= 30);
    }

    #[test]
    fn kotlin_extracts_grpc_graphql_http4k_entrypoints_and_db_config() {
        let src = r#"
package com.example.extra

import io.grpc.kotlin.*
import com.netflix.graphql.dgs.*
import org.http4k.core.Method
import org.http4k.routing.bind

class GreeterGrpcService : GreeterCoroutineImplBase() {
    suspend fun sayHello(name: String): String = "hi $name"
}

class UserResolver {
    @DgsQuery(field = "userById")
    fun getUser(id: String): String = id
}

val routes = "/ping" bind Method.GET

fun main() {
    val driver = "org.postgresql.Driver"
    val ch = MethodChannel(messenger, "app/native")
}
"#;
        let pf = parse_kt("src/main/kotlin/Extra.kt", src);
        let eps: Vec<_> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.as_str())
            .collect();
        assert!(eps.contains(&"RPC /Greeter/sayHello"), "eps={eps:?}");
        assert!(eps.contains(&"GRAPHQL /userById"), "eps={eps:?}");
        assert!(eps.contains(&"GET /ping"), "eps={eps:?}");
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::EntryPoint && n.name == "main"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::EntryPoint && n.name == "MethodChannel app/native"));
        assert!(pf
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Database && n.name == "PostgreSQL"));
    }
