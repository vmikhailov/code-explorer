use super::*;

pub(super) fn specs() -> Vec<DeclarativeExtension> {
    vec![
        // =====================================================================
        // 8. Resilience, Observability, AI, Security & Testing
        // =====================================================================
        DeclarativeExtension {
            id: "resilience4j",
            name: "Resilience4j",
            supported_patterns: &["io.github.resilience4j.*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "micrometer-otel",
            name: "Micrometer & OpenTelemetry Java",
            supported_patterns: &[
                "io.micrometer*",
                "io.opentelemetry*",
                "com.netflix.spectator*",
                "org.apache.skywalking*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "langchain4j-spring-ai",
            name: "LangChain4j & Spring AI",
            supported_patterns: &["dev.langchain4j.*", "org.springframework.ai.*", "com.openai*"],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["generate", "chat", "prompt", "call"],
                receiver_hints: &["chatclient", "chatmodel", "llm", "openai", "ai"],
                url_arg_index: 0,
                service_label: "llm:java-ai",
            }],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "spring-security-auth",
            name: "Spring Security, Sa-Token, Shiro, Casbin & JWT",
            supported_patterns: &[
                "org.springframework.security*",
                "cn.dev33.satoken*",
                "org.apache.shiro*",
                "org.casbin.jcasbin*",
                "org.pac4j*",
                "io.jsonwebtoken*",
                "com.auth0.jwt*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "java-test",
            name: "Java Test Frameworks (JUnit / TestNG / Mockito / AssertJ)",
            supported_patterns: &[
                "org.junit.*",
                "junit.*",
                "org.testng*",
                "org.mockito*",
                "org.assertj*",
                "org.spockframework*",
                "org.testcontainers*",
            ],
            is_built_in: false,
            data_store_rules: &[],
            messaging_rules: &[],
            outbound_http_rules: &[],
            sql_sink_rules: &[],
            http_route_rules: &[],
            ..DeclarativeExtension::EMPTY
        },
        DeclarativeExtension {
            id: "spring-cloud-gateway",
            name: "Spring Cloud Gateway",
            supported_patterns: &["org.springframework.cloud.gateway.*"],
            is_built_in: false,
            http_route_rules: &[HttpRouteRule {
                methods: &["path", "route"],
                receiver_hints: &["routes", "builder", "r", "p"],
                route_arg_index: 0,
            }],
            outbound_http_rules: &[OutboundHttpRule {
                methods: &["uri"],
                receiver_hints: &[],
                url_arg_index: 0,
                service_label: "gateway-upstream",
            }],
            ..DeclarativeExtension::EMPTY
        },
    ]
}
