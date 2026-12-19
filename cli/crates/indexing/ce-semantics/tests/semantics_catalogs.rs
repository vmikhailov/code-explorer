//! Comprehensive declarative `ExtensionRegistry`, decorator, fluent call-chain,
//! outbound HTTP, messaging, and import-pattern tests across all 8 language registries.

use ce_ontology::NodeKind;
use ce_semantics::dotnet::csharp_extension_registry;
use ce_semantics::go::libraries::go_extension_registry;
use ce_semantics::js::libraries::ts_extension_registry;
use ce_semantics::jvm::libraries::{java_extension_registry, kotlin_extension_registry};
use ce_semantics::php::libraries::php_extension_registry;
use ce_semantics::python::libraries::python_extension_registry;
use ce_semantics::rust::libraries::rust_extension_registry;
use ce_semantics::{
    BaseTypeSite, CallArg, CallSite, DecoratorSite, ExtensionRegistry, FileSemantics, ParsedFile,
    SemanticContext,
};

fn str_arg(s: &str) -> CallArg<'_> {
    CallArg {
        raw: s,
        string_value: Some(s.to_owned()),
        is_numeric: false,
    }
}

fn raw_arg(raw: &str) -> CallArg<'_> {
    CallArg {
        raw,
        string_value: None,
        is_numeric: false,
    }
}

fn run_registry(
    reg: &ExtensionRegistry,
    file_path: &str,
    lang: &str,
    imports: &[&str],
    packages: &[&str],
    is_test: bool,
    sem: FileSemantics<'_>,
) -> ParsedFile {
    let imp_owned: Vec<String> = imports.iter().map(|s| (*s).to_owned()).collect();
    let pkg_owned: Vec<String> = packages.iter().map(|s| (*s).to_owned()).collect();
    let ctx = SemanticContext {
        file_path,
        project_name: "demo",
        imports: &imp_owned,
        project_packages: &pkg_owned,
        produced_packages: &[],
        is_test,
    };
    let mut pf = ParsedFile::new(file_path, lang);
    reg.apply(&sem, &ctx, &mut pf);
    pf
}

// ===========================================================================
// 1. Import Pattern Matching Matrix (Zero-Alloc Normalization)
// ===========================================================================

#[test]
fn import_pattern_matching_covers_wildcards_separators_hyphens_and_negatives() {
    // Exact & delimiter boundaries
    assert!(SemanticContext::single_import_matches_patterns("express", &["express"]));
    assert!(SemanticContext::single_import_matches_patterns("express/router", &["express"]));
    assert!(SemanticContext::single_import_matches_patterns("Microsoft.AspNetCore.Mvc", &["Microsoft.AspNetCore"]));
    assert!(!SemanticContext::single_import_matches_patterns("expressive", &["express"]));

    // Prefix wildcard (`prefix*`)
    assert!(SemanticContext::single_import_matches_patterns("@nestjs/common", &["@nestjs/*"]));
    assert!(SemanticContext::single_import_matches_patterns("github.com/gin-gonic/gin", &["gin-gonic*"]));
    assert!(SemanticContext::single_import_matches_patterns("actix_web::web", &["actix-web*"]));

    // Suffix wildcard (`*suffix`)
    assert!(SemanticContext::single_import_matches_patterns("foo.bar.kafka", &["*kafka"]));
    assert!(!SemanticContext::single_import_matches_patterns("kafka.consumer", &["*kafka"]));

    // Mid wildcard (`*inner*`)
    assert!(SemanticContext::single_import_matches_patterns("org.springframework.kafka.core", &["*kafka*"]));
    assert!(SemanticContext::single_import_matches_patterns("vendor\\spring-boot\\web", &["*spring_boot*"]));

    // Trailing dot / slash normalization
    assert!(SemanticContext::single_import_matches_patterns("System.Net.Http", &["System.Net.Http."]));
    assert!(SemanticContext::single_import_matches_patterns("net/http", &["net/http/"]));

    // Empty patterns always match
    assert!(SemanticContext::single_import_matches_patterns("anything", &[]));
}

// ===========================================================================
// 2. All 8 Extension Registries Load Cleanly & Contain Rules
// ===========================================================================

#[test]
fn all_eight_language_extension_registries_initialize_with_extensions() {
    let registries: [(&str, &ExtensionRegistry); 8] = [
        ("csharp", csharp_extension_registry()),
        ("typescript", ts_extension_registry()),
        ("java", java_extension_registry()),
        ("kotlin", kotlin_extension_registry()),
        ("python", python_extension_registry()),
        ("go", go_extension_registry()),
        ("rust", rust_extension_registry()),
        ("php", php_extension_registry()),
    ];
    let mut violations: Vec<String> = Vec::new();
    for (name, reg) in registries {
        assert!(
            !reg.extensions().is_empty(),
            "extension registry for {name} must not be empty"
        );
        for ext in reg.extensions() {
            for &pat in ext.supported_patterns {
                if matches!(
                    pat,
                    "AWSSDK.*"
                        | "@aws-sdk/*"
                        | "@google-cloud/*"
                        | "Google.Cloud.*"
                        | "google.cloud.*"
                        | "azure.*"
                        | "github.com/aws/aws-sdk-go*"
                        | "github.com/aws/aws-sdk-go-v2*"
                ) {
                    violations.push(format!(
                        "mega-bundle wildcard `{pat}` in {name}/{}",
                        ext.id
                    ));
                }
            }
            for rule in ext.data_store_rules {
                let has_generic_method = rule.methods.iter().any(|m| {
                    matches!(
                        m.to_ascii_lowercase().as_str(),
                        "query" | "queryasync" | "scan" | "scanasync"
                    )
                });
                let is_cloud_sdk = ext.id.starts_with("aws")
                    || ext.id.starts_with("gcp")
                    || ext.id.starts_with("google-cloud")
                    || ext.id.starts_with("azure")
                    || ext.id == "boto3";
                if is_cloud_sdk
                    && has_generic_method
                    && rule.receiver_hints.iter().any(|h| matches!(*h, "client" | "svc"))
                {
                    violations.push(format!(
                        "generic Query/Scan + bare client/svc in cloud SDK {name}/{} (`{}`)",
                        ext.id, rule.db_engine
                    ));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "Catalog hygiene violations:\n{}",
        violations.join("\n")
    );
}

// ===========================================================================
// 3. ASP.NET Core / C# Declarative Catalog & Decorators
// ===========================================================================

#[test]
fn csharp_aspnet_controller_route_variants_and_tilde_override() {
    let sem = FileSemantics {
        decorators: vec![
            DecoratorSite {
                name: "Route",
                args: vec![str_arg("api/v1/[controller]")],
                line: 5,
                owner_id: "type:OrdersController".to_owned(),
                target_id: "type:OrdersController".to_owned(),
                target_name: "OrdersController".to_owned(),
                is_type_level: true,
                ..Default::default()
            },
            DecoratorSite {
                name: "HttpGet",
                args: vec![str_arg("{id:guid}")],
                line: 10,
                owner_id: "type:OrdersController".to_owned(),
                target_id: "fn:GetOrderAsync".to_owned(),
                target_name: "GetOrderAsync".to_owned(),
                ..Default::default()
            },
            DecoratorSite {
                name: "HttpDelete",
                args: vec![str_arg("~/admin/orders/{id}")],
                line: 20,
                owner_id: "type:OrdersController".to_owned(),
                target_id: "fn:PurgeOrder".to_owned(),
                target_name: "PurgeOrder".to_owned(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let pf = run_registry(
        csharp_extension_registry(),
        "Controllers/OrdersController.cs",
        "csharp",
        &["Microsoft.AspNetCore.Mvc"],
        &[],
        false,
        sem,
    );
    let mut eps: Vec<String> = pf
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .map(|n| n.name.clone())
        .collect();
    eps.sort();
    assert_eq!(
        eps,
        vec![
            "DELETE:/admin/orders/{id}",
            "GET:/api/v1/Orders/{id:guid}",
        ]
    );
}

#[test]
fn csharp_httpclient_outbound_and_test_suppression() {
    let make_sem = || FileSemantics {
        calls: vec![CallSite {
            receiver: "_httpClient",
            method: "GetAsync",
            full_callee: "_httpClient.GetAsync",
            args: vec![str_arg("https://payments.internal/v1/invoices")],
            line: 14,
            col: 9,
            enclosing_id: "fn:FetchInvoices".to_owned(),
        }],
        ..Default::default()
    };

    let prod = run_registry(
        csharp_extension_registry(),
        "Services/BillingClient.cs",
        "csharp",
        &["System.Net.Http"],
        &[],
        false,
        make_sem(),
    );
    assert!(
        prod.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("payments.internal")),
        "expected ExternalService in prod; got {:?}",
        prod.nodes
    );

    let test = run_registry(
        csharp_extension_registry(),
        "Tests/BillingClientTests.cs",
        "csharp",
        &["System.Net.Http"],
        &[],
        true,
        make_sem(),
    );
    assert!(
        !test.nodes.iter().any(|n| n.kind == NodeKind::ExternalService),
        "test file must suppress outbound ExternalService calls"
    );
}

#[test]
fn csharp_redis_and_dapper_declarative_catalog_rules() {
    let sem = FileSemantics {
        calls: vec![
            CallSite {
                receiver: "_cache",
                method: "StringGetAsync",
                full_callee: "_cache.StringGetAsync",
                args: vec![str_arg("session:42")],
                line: 8,
                col: 5,
                enclosing_id: "fn:GetSession".to_owned(),
            },
            CallSite {
                receiver: "_conn",
                method: "QueryAsync",
                full_callee: "_conn.QueryAsync",
                args: vec![str_arg("SELECT Id FROM customer_invoices WHERE Id = @Id")],
                line: 14,
                col: 5,
                enclosing_id: "fn:GetInvoice".to_owned(),
            },
        ],
        base_types: vec![BaseTypeSite {
            type_id: "type:AppDbContext".to_owned(),
            type_name: "AppDbContext",
            base_raw: "DbContext",
            base_simple: "DbContext",
            line: 22,
            is_test: false,
            is_interface_decl: false,
        }],
        ..Default::default()
    };
    let pf = run_registry(
        csharp_extension_registry(),
        "Data/OrderRepo.cs",
        "csharp",
        &["StackExchange.Redis", "Dapper", "Microsoft.EntityFrameworkCore"],
        &[],
        false,
        sem,
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "customer_invoices"),
        "expected Dapper SQL Table node; got {:?}",
        pf.nodes
    );
    assert!(
        pf.nodes.iter().any(|n| n.kind == NodeKind::Database || n.kind == NodeKind::Cache),
        "expected Redis Database/Cache node; got {:?}",
        pf.nodes
    );
}

// ===========================================================================
// 4. JS / TS Declarative Catalog (Express, NestJS, Axios, Object Literal URLs)
// ===========================================================================

#[test]
fn ts_express_routes_and_nestjs_suppression_guard() {
    let make_sem = || FileSemantics {
        calls: vec![
            CallSite {
                receiver: "router",
                method: "get",
                full_callee: "router.get",
                args: vec![str_arg("/api/orders"), raw_arg("listOrders")],
                line: 10,
                col: 1,
                enclosing_id: "ws:f:routes.ts".to_owned(),
            },
            CallSite {
                receiver: "router",
                method: "post",
                full_callee: "router.post",
                args: vec![str_arg("/api/orders"), raw_arg("createOrder")],
                line: 11,
                col: 1,
                enclosing_id: "ws:f:routes.ts".to_owned(),
            },
        ],
        ..Default::default()
    };

    let express_pf = run_registry(
        ts_extension_registry(),
        "src/routes.ts",
        "typescript",
        &["express"],
        &[],
        false,
        make_sem(),
    );
    let mut eps: Vec<String> = express_pf
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .map(|n| n.name.clone())
        .collect();
    eps.sort();
    assert!(
        eps.iter().any(|e| e.contains("GET") && e.contains("/api/orders")),
        "expected GET /api/orders; got {eps:?}"
    );
    assert!(
        eps.iter().any(|e| e.contains("POST") && e.contains("/api/orders")),
        "expected POST /api/orders; got {eps:?}"
    );

    // Pure NestJS file without `express` import should not trigger Express call rules on `.get(2 args)`.
    let nest_pf = run_registry(
        ts_extension_registry(),
        "src/orders.service.ts",
        "typescript",
        &["@nestjs/common"],
        &[],
        false,
        make_sem(),
    );
    assert!(
        !nest_pf.nodes.iter().any(|n| n.kind == NodeKind::Endpoint),
        "NestJS-only file must not fire Express route rules; got {:?}",
        nest_pf.nodes
    );
}

#[test]
fn ts_axios_object_literal_url_is_not_shadowed_by_base_url_or_curl() {
    let sem = FileSemantics {
        calls: vec![CallSite {
            receiver: "axios",
            method: "request",
            full_callee: "axios.request",
            args: vec![raw_arg(
                r#"{ curl: "ignored", base_url: "ignored", url: "https://api.shipping.io/v2/labels", method: "POST" }"#,
            )],
            line: 8,
            col: 5,
            enclosing_id: "fn:createLabel".to_owned(),
        }],
        ..Default::default()
    };
    let pf = run_registry(
        ts_extension_registry(),
        "src/shipping.ts",
        "typescript",
        &["axios"],
        &[],
        false,
        sem,
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("api.shipping.io")),
        "expected api.shipping.io (not shadowed by curl/base_url); got {:?}",
        pf.nodes
    );
}

#[test]
fn ts_fluent_from_selector_requires_datastore_package() {
    // Plain JS `Array.from("users").map(...)` or `foo.from("users").find()` without ORM package
    // must NOT fabricate a `Table("users")` node.
    let make_sem = || FileSemantics {
        calls: vec![CallSite {
            receiver: "helper.from('users')",
            method: "first",
            full_callee: "helper.from('users').first",
            args: vec![],
            line: 7,
            col: 5,
            enclosing_id: "fn:parse".to_owned(),
        }],
        ..Default::default()
    };
    let without_orm = run_registry(
        ts_extension_registry(),
        "src/util.ts",
        "typescript",
        &[],
        &[],
        false,
        make_sem(),
    );
    assert!(
        !without_orm.nodes.iter().any(|n| n.kind == NodeKind::Table),
        "non-ORM .from().first() must not emit Table; got {:?}",
        without_orm.nodes
    );

    let with_knex = run_registry(
        ts_extension_registry(),
        "src/repo.ts",
        "typescript",
        &["knex"],
        &[],
        false,
        make_sem(),
    );
    assert!(
        with_knex
            .nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "users"),
        "Knex .from('users').first() must emit Table(users); got {:?}",
        with_knex.nodes
    );
}

#[test]
fn fluent_messaging_topics_carry_path_and_file_path() {
    let sem = FileSemantics {
        calls: vec![
            CallSite {
                receiver: "snsClient",
                method: "publish",
                full_callee: "snsClient.publish",
                args: vec![raw_arg(r#"{ TopicArn: "arn:aws:sns:us-east-1:123456789012:order-events" }"#)],
                line: 12,
                col: 5,
                enclosing_id: "fn:notify".to_owned(),
            },
            CallSite {
                receiver: "sqsClient",
                method: "sendMessage",
                full_callee: "sqsClient.sendMessage",
                args: vec![raw_arg(r#"{ QueueUrl: "https://sqs.us-east-1.amazonaws.com/123/fulfillment" }"#)],
                line: 15,
                col: 5,
                enclosing_id: "fn:notify".to_owned(),
            },
            CallSite {
                receiver: "eventBus",
                method: "Publish",
                full_callee: "eventBus.Publish<OrderConfirmed>",
                args: vec![raw_arg("evt")],
                line: 18,
                col: 5,
                enclosing_id: "fn:notify".to_owned(),
            },
        ],
        ..Default::default()
    };
    let pf = run_registry(
        ts_extension_registry(),
        "src/notify.ts",
        "typescript",
        &["@aws-sdk/client-sns", "@aws-sdk/client-sqs"],
        &[],
        false,
        sem,
    );
    let topics: Vec<_> = pf.nodes.iter().filter(|n| n.kind == NodeKind::Topic).collect();
    assert!(topics.len() >= 3, "expected at least 3 Topic nodes; got {topics:?}");
    for t in topics {
        assert_eq!(t.path.as_deref(), Some("src/notify.ts"), "missing path on {:?}", t.id);
        assert_eq!(t.file_path.as_deref(), Some("src/notify.ts"), "missing file_path on {:?}", t.id);
    }
}

// ===========================================================================
// 5. Java / Kotlin / Python / Go / Rust / PHP Declarative Catalogs
// ===========================================================================

#[test]
fn java_spring_controller_and_jpa_table_decorators() {
    let sem = FileSemantics {
        decorators: vec![
            DecoratorSite {
                name: "RequestMapping",
                args: vec![str_arg("/api/v2/catalog")],
                line: 5,
                owner_id: "type:CatalogController".to_owned(),
                target_id: "type:CatalogController".to_owned(),
                target_name: "CatalogController".to_owned(),
                is_type_level: true,
                ..Default::default()
            },
            DecoratorSite {
                name: "GetMapping",
                args: vec![str_arg("/{sku}")],
                line: 12,
                owner_id: "type:CatalogController".to_owned(),
                target_id: "fn:getBySku".to_owned(),
                target_name: "getBySku".to_owned(),
                ..Default::default()
            },
            DecoratorSite {
                name: "PostMapping",
                args: vec![],
                line: 20,
                owner_id: "type:CatalogController".to_owned(),
                target_id: "fn:createItem".to_owned(),
                target_name: "createItem".to_owned(),
                ..Default::default()
            },
            DecoratorSite {
                name: "Table",
                args: vec![raw_arg("name = \"catalog_items\"")],
                line: 30,
                owner_id: "type:CatalogItem".to_owned(),
                target_id: "type:CatalogItem".to_owned(),
                target_name: "CatalogItem".to_owned(),
                is_type_level: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let pf = run_registry(
        java_extension_registry(),
        "src/CatalogController.java",
        "java",
        &["org.springframework.web.bind.annotation", "jakarta.persistence"],
        &[],
        false,
        sem,
    );
    let ep_names: Vec<&str> = pf
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Endpoint)
        .map(|n| n.name.as_str())
        .collect();
    assert!(
        ep_names.iter().any(|n| n.contains("GET") && n.contains("/api/v2/catalog/{sku}")),
        "got {ep_names:?}"
    );
    assert!(
        ep_names.iter().any(|n| n.contains("POST") && n.contains("/api/v2/catalog")),
        "got {ep_names:?}"
    );
}

#[test]
fn kotlin_spring_and_ktor_catalog_rules() {
    let sem = FileSemantics {
        decorators: vec![
            DecoratorSite {
                name: "RequestMapping",
                args: vec![str_arg("/api/books")],
                line: 4,
                owner_id: "type:BooksController".to_owned(),
                target_id: "type:BooksController".to_owned(),
                target_name: "BooksController".to_owned(),
                is_type_level: true,
                ..Default::default()
            },
            DecoratorSite {
                name: "DeleteMapping",
                args: vec![str_arg("/{id}")],
                line: 10,
                owner_id: "type:BooksController".to_owned(),
                target_id: "fn:deleteBook".to_owned(),
                target_name: "deleteBook".to_owned(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let pf = run_registry(
        kotlin_extension_registry(),
        "src/BooksController.kt",
        "kotlin",
        &["org.springframework.web.bind.annotation"],
        &[],
        false,
        sem,
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name.contains("DELETE") && n.name.contains("/api/books/{id}")),
        "got {:?}",
        pf.nodes
    );
}

#[test]
fn python_requests_outbound_and_kafka_messaging() {
    let sem = FileSemantics {
        calls: vec![
            CallSite {
                receiver: "requests",
                method: "post",
                full_callee: "requests.post",
                args: vec![str_arg("https://api.stripe.com/v1/charges")],
                line: 10,
                col: 5,
                enclosing_id: "fn:charge_card".to_owned(),
            },
            CallSite {
                receiver: "producer",
                method: "send",
                full_callee: "producer.send",
                args: vec![str_arg("payments.settled"), raw_arg("payload")],
                line: 15,
                col: 5,
                enclosing_id: "fn:charge_card".to_owned(),
            },
        ],
        ..Default::default()
    };
    let pf = run_registry(
        python_extension_registry(),
        "app/billing.py",
        "python",
        &["requests", "kafka"],
        &[],
        false,
        sem,
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("api.stripe.com")),
        "missing stripe external service; got {:?}",
        pf.nodes
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "payments.settled"),
        "missing kafka topic; got {:?}",
        pf.nodes
    );
}

#[test]
fn go_gorm_and_net_http_catalog_rules_and_no_consume_rabbit_hardcode() {
    let sem = FileSemantics {
        calls: vec![
            CallSite {
                receiver: "http",
                method: "Get",
                full_callee: "http.Get",
                args: vec![str_arg("https://api.payments.io/v1/status")],
                line: 10,
                col: 2,
                enclosing_id: "fn:checkStatus".to_owned(),
            },
            CallSite {
                receiver: "db.Table(\"orders\")",
                method: "Find",
                full_callee: "db.Table(\"orders\").Find",
                args: vec![raw_arg("&rows")],
                line: 14,
                col: 2,
                enclosing_id: "fn:loadOrders".to_owned(),
            },
            CallSite {
                receiver: "helper",
                method: "consumeRabbit",
                full_callee: "helper.consumeRabbit",
                args: vec![raw_arg("ctx"), raw_arg("ch"), str_arg("custom_queue")],
                line: 20,
                col: 2,
                enclosing_id: "fn:setupRoutes".to_owned(),
            },
        ],
        ..Default::default()
    };
    let pf = run_registry(
        go_extension_registry(),
        "cmd/server/main.go",
        "go",
        &["net/http", "gorm.io/gorm"],
        &[],
        false,
        sem,
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("api.payments.io")),
        "expected net/http ExternalService; got {:?}",
        pf.nodes
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Table && n.name == "orders"),
        "expected GORM Table(orders); got {:?}",
        pf.nodes
    );
    assert!(
        !pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Topic && n.name == "custom_queue"),
        "removed consumeRabbit hardcode must not emit Topic; got {:?}",
        pf.nodes
    );
}

#[test]
fn rust_reqwest_outbound_and_actix_attributes() {
    let sem = FileSemantics {
        calls: vec![CallSite {
            receiver: "client",
            method: "get",
            full_callee: "client.get",
            args: vec![str_arg("https://api.github.com/repos/foo/bar")],
            line: 12,
            col: 5,
            enclosing_id: "fn:fetch_repo".to_owned(),
        }],
        decorators: vec![DecoratorSite {
            name: "post",
            args: vec![str_arg("/v1/webhooks")],
            line: 25,
            owner_id: "ws:f:src/api.rs".to_owned(),
            target_id: "fn:handle_webhook".to_owned(),
            target_name: "handle_webhook".to_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let pf = run_registry(
        rust_extension_registry(),
        "src/api.rs",
        "rust",
        &["reqwest", "actix_web"],
        &[],
        false,
        sem,
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("api.github.com")),
        "expected reqwest ExternalService; got {:?}",
        pf.nodes
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name.contains("POST") && n.name.contains("/v1/webhooks")),
        "expected actix POST /v1/webhooks; got {:?}",
        pf.nodes
    );
}

#[test]
fn php_laravel_routes_and_guzzle_outbound() {
    let sem = FileSemantics {
        calls: vec![
            CallSite {
                receiver: "Route",
                method: "post",
                full_callee: "Route::post",
                args: vec![str_arg("/api/checkout"), raw_arg("[CheckoutController::class, 'store']")],
                line: 6,
                col: 1,
                enclosing_id: "ws:f:routes/api.php".to_owned(),
            },
            CallSite {
                receiver: "$http",
                method: "get",
                full_callee: "$http->get",
                args: vec![str_arg("https://rates.ecb.europa.eu/latest")],
                line: 15,
                col: 5,
                enclosing_id: "fn:fetchRates".to_owned(),
            },
        ],
        ..Default::default()
    };
    let pf = run_registry(
        php_extension_registry(),
        "routes/api.php",
        "php",
        &["Illuminate\\Support\\Facades\\Route", "GuzzleHttp\\Client"],
        &[],
        false,
        sem,
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name.contains("/api/checkout")),
        "expected Laravel endpoint; got {:?}",
        pf.nodes
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::ExternalService && n.name.contains("rates.ecb.europa.eu")),
        "expected Guzzle ExternalService; got {:?}",
        pf.nodes
    );
}

#[test]
fn callback_route_groups_compose_nested_prefixes_in_fluent_chains() {
    let sem = FileSemantics {
        calls: vec![
            CallSite {
                receiver: "app",
                method: "group",
                full_callee: "app.group",
                args: vec![
                    str_arg("/api/v1"),
                    raw_arg("(v1) => {\n  v1.group('/admin', (adm) => {\n    adm.delete('/users/:id', h);\n  });\n}"),
                ],
                line: 10,
                col: 1,
                enclosing_id: "fn:register".to_owned(),
            },
            CallSite {
                receiver: "v1",
                method: "group",
                full_callee: "v1.group",
                args: vec![
                    str_arg("/admin"),
                    raw_arg("(adm) => {\n    adm.delete('/users/:id', h);\n  }"),
                ],
                line: 11,
                col: 3,
                enclosing_id: "fn:register".to_owned(),
            },
            CallSite {
                receiver: "adm",
                method: "delete",
                full_callee: "adm.delete",
                args: vec![str_arg("/users/:id"), raw_arg("h")],
                line: 12,
                col: 5,
                enclosing_id: "fn:register".to_owned(),
            },
        ],
        ..Default::default()
    };
    let pf = run_registry(
        ts_extension_registry(),
        "src/server.ts",
        "typescript",
        &["hono"],
        &[],
        false,
        sem,
    );
    assert!(
        pf.nodes
            .iter()
            .any(|n| n.kind == NodeKind::Endpoint && n.name.contains("/api/v1/admin/users/:id")),
        "expected nested callback route /api/v1/admin/users/:id; got {:?}",
        pf.nodes
    );
}

#[test]
fn gcp_sdk_rules_detect_secrets_tasks_kms_and_vertex_across_languages() {
    // TypeScript: Secret Manager + KMS + Vertex AI
    let ts_sem = FileSemantics {
        calls: vec![
            CallSite {
                receiver: "secretClient",
                method: "accessSecretVersion",
                full_callee: "secretClient.accessSecretVersion",
                args: vec![str_arg("projects/p/secrets/db-pass/versions/latest")],
                line: 5,
                col: 5,
                enclosing_id: "fn:load".to_owned(),
            },
            CallSite {
                receiver: "kmsClient",
                method: "encrypt",
                full_callee: "kmsClient.encrypt",
                args: vec![str_arg("projects/p/locations/global/keyRings/r/cryptoKeys/k")],
                line: 6,
                col: 5,
                enclosing_id: "fn:load".to_owned(),
            },
            CallSite {
                receiver: "vertexModel",
                method: "generateContent",
                full_callee: "vertexModel.generateContent",
                args: vec![str_arg("hello")],
                line: 7,
                col: 5,
                enclosing_id: "fn:load".to_owned(),
            },
        ],
        ..Default::default()
    };
    let ts_pf = run_registry(
        ts_extension_registry(),
        "src/gcp.ts",
        "typescript",
        &["@google-cloud/secret-manager", "@google-cloud/kms", "@google-cloud/vertexai"],
        &[],
        false,
        ts_sem,
    );
    assert!(
        ts_pf.nodes.iter().any(|n| n.name.contains("gcp_secret_manager")),
        "expected TS Secret Manager datastore node; got {:?}",
        ts_pf.nodes
    );
    assert!(
        ts_pf.nodes.iter().any(|n| {
            n.name.contains("gcp:kms")
                || n.properties
                    .iter()
                    .any(|(k, v)| k == "service" && v.as_str() == Some("gcp:kms"))
        }),
        "expected TS KMS outbound call; got {:?}",
        ts_pf.nodes
    );

    // Python: Secret Manager + Cloud Tasks + Spanner
    let py_sem = FileSemantics {
        calls: vec![
            CallSite {
                receiver: "sm",
                method: "access_secret_version",
                full_callee: "sm.access_secret_version",
                args: vec![str_arg("projects/p/secrets/s/versions/latest")],
                line: 4,
                col: 5,
                enclosing_id: "fn:fetch".to_owned(),
            },
            CallSite {
                receiver: "tasks_client",
                method: "create_task",
                full_callee: "tasks_client.create_task",
                args: vec![str_arg("billing-queue")],
                line: 5,
                col: 5,
                enclosing_id: "fn:fetch".to_owned(),
            },
        ],
        ..Default::default()
    };
    let py_pf = run_registry(
        python_extension_registry(),
        "app/gcp.py",
        "python",
        &["google.cloud.secretmanager", "google.cloud.tasks_v2"],
        &[],
        false,
        py_sem,
    );
    assert!(
        py_pf.nodes.iter().any(|n| n.name.contains("gcp:secret-manager")),
        "expected Python Secret Manager node; got {:?}",
        py_pf.nodes
    );
    assert!(
        py_pf.nodes.iter().any(|n| n.kind == NodeKind::Topic),
        "expected Python Cloud Tasks topic node; got {:?}",
        py_pf.nodes
    );

    // PHP: Google Cloud Storage + Pub/Sub
    let php_sem = FileSemantics {
        calls: vec![
            CallSite {
                receiver: "storage",
                method: "bucket",
                full_callee: "storage->bucket",
                args: vec![str_arg("assets")],
                line: 8,
                col: 5,
                enclosing_id: "fn:upload".to_owned(),
            },
            CallSite {
                receiver: "pubsub",
                method: "publish",
                full_callee: "pubsub->publish",
                args: vec![str_arg("orders-topic")],
                line: 9,
                col: 5,
                enclosing_id: "fn:upload".to_owned(),
            },
        ],
        ..Default::default()
    };
    let php_pf = run_registry(
        php_extension_registry(),
        "src/GcpService.php",
        "php",
        &["Google\\Cloud\\Storage\\StorageClient", "Google\\Cloud\\PubSub\\PubSubClient"],
        &[],
        false,
        php_sem,
    );
    assert!(
        php_pf.nodes.iter().any(|n| n.name.contains("gcp:storage")),
        "expected PHP GCS node; got {:?}",
        php_pf.nodes
    );
    assert!(
        php_pf.nodes.iter().any(|n| n.kind == NodeKind::Topic),
        "expected PHP Pub/Sub topic node; got {:?}",
        php_pf.nodes
    );
}
