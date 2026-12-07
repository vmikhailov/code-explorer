use crate::ast_common::emit_external_service_call;
use crate::ir::ParsedFile;
use crate::uri::{ParsedUri, ServiceTarget, is_valid_service_host, parse_service_target, parse_uri};
use ce_ontology::{NodeKind, RelationshipKind};

#[test]
fn parse_uri_standard_https_with_port_query_fragment() {
    assert_eq!(
        parse_uri("https://api.example.com:8443/v1/users/{id}?active=true#top"),
        Some(ParsedUri {
            scheme: "https",
            host: "api.example.com",
            port: Some(8443),
            path: "/v1/users/{id}",
            query: Some("active=true"),
            fragment: Some("top"),
        })
    );
}

#[test]
fn parse_uri_preserves_non_http_schemes() {
    assert_eq!(
        parse_uri("grpc://orders.internal:50051/orders.OrderService"),
        Some(ParsedUri {
            scheme: "grpc",
            host: "orders.internal",
            port: Some(50051),
            path: "/orders.OrderService",
            query: None,
            fragment: None,
        })
    );
    assert_eq!(
        parse_uri("cf-binding://AUTH_SVC"),
        Some(ParsedUri {
            scheme: "cf-binding",
            host: "AUTH_SVC",
            port: None,
            path: "",
            query: None,
            fragment: None,
        })
    );
    assert_eq!(
        parse_uri("wss://stream.example.com/live"),
        Some(ParsedUri {
            scheme: "wss",
            host: "stream.example.com",
            port: None,
            path: "/live",
            query: None,
            fragment: None,
        })
    );
}

#[test]
fn parse_uri_handles_ipv6_and_userinfo() {
    assert_eq!(
        parse_uri("http://[::1]:8080/health"),
        Some(ParsedUri {
            scheme: "http",
            host: "[::1]",
            port: Some(8080),
            path: "/health",
            query: None,
            fragment: None,
        })
    );
    assert_eq!(
        parse_uri("https://user:secret@billing.internal/v2/invoices"),
        Some(ParsedUri {
            scheme: "https",
            host: "billing.internal",
            port: None,
            path: "/v2/invoices",
            query: None,
            fragment: None,
        })
    );
}

#[test]
fn parse_uri_rejects_malformed_and_relative_inputs() {
    assert_eq!(parse_uri(""), None);
    assert_eq!(parse_uri("/api/v1/users"), None);
    assert_eq!(parse_uri("http:/api.example.com"), None);
    assert_eq!(parse_uri("https:/missing-slash"), None);
    assert_eq!(parse_uri("123://bad-scheme.com"), None);
    assert_eq!(parse_uri("https://"), None);
    assert_eq!(parse_uri("https://host:notaport/x"), None);
    assert_eq!(parse_uri("https://\"foo\" + bar/x"), None);
    assert_eq!(parse_uri("https://..bad/x"), None);
}

#[test]
fn parse_service_target_handles_uri_and_logical_service_names() {
    assert_eq!(
        parse_service_target(
            "https://api.stripe.com/v1/charges",
            "https://api.stripe.com/v1/charges",
        ),
        Some(ServiceTarget {
            scheme: "https",
            host: "api.stripe.com",
            port: None,
            display_name: "api.stripe.com",
        })
    );
    assert_eq!(
        parse_service_target("AUTH_SVC", "cf-binding://AUTH_SVC"),
        Some(ServiceTarget {
            scheme: "cf-binding",
            host: "AUTH_SVC",
            port: None,
            display_name: "AUTH_SVC",
        })
    );
    assert_eq!(
        parse_service_target("OrdersClient", "/api/orders"),
        Some(ServiceTarget {
            scheme: "http",
            host: "OrdersClient",
            port: None,
            display_name: "OrdersClient",
        })
    );
    assert_eq!(
        parse_service_target("refit:/v1/payments/{id}", "/v1/payments/{id}"),
        Some(ServiceTarget {
            scheme: "refit",
            host: "/v1/payments/{id}",
            port: None,
            display_name: "refit:/v1/payments/{id}",
        })
    );
    assert_eq!(
        parse_service_target("inventory.internal:5001", "https://inventory.internal:5001"),
        Some(ServiceTarget {
            scheme: "https",
            host: "inventory.internal",
            port: Some(5001),
            display_name: "inventory.internal:5001",
        })
    );
    assert_eq!(parse_service_target("http:/broken", ""), None);

    assert_eq!(parse_service_target("https", ""), None);
    assert_eq!(parse_service_target("/relative/only", "/relative/only"), None);
    assert_eq!(parse_service_target("\"foo\" + bar", ""), None);
    assert!(!is_valid_service_host("http"));
    assert!(!is_valid_service_host(""));
}

#[test]
fn emit_external_service_call_uses_uri_and_separates_node_and_edge_props() {
    let mut pf = ParsedFile::new("src/client.rs", "rust");

    assert_eq!(
        emit_external_service_call(&mut pf, "src/client.rs", "fn:1", "http:/broken", "get", "", 10),
        None
    );
    assert!(pf.nodes.is_empty());
    assert!(pf.edges.is_empty());

    let eid = emit_external_service_call(
        &mut pf,
        "src/client.rs",
        "fn:1",
        "grpc://orders.internal:50051/orders.OrderService",
        "rpc",
        "grpc://orders.internal:50051/orders.OrderService",
        42,
    );
    assert_eq!(eid.as_deref(), Some("ws:es:grpc:orders.internal"));

    let Some(node) = pf.nodes.iter().find(|n| n.kind == NodeKind::ExternalService) else {
        panic!("expected ExternalService node");
    };
    assert_eq!(node.name, "orders.internal");
    assert_eq!(node.prop("scheme").and_then(|v| v.as_str()), Some("grpc"));
    assert_eq!(node.prop("host").and_then(|v| v.as_str()), Some("orders.internal"));
    assert_eq!(node.prop("port").and_then(|v| v.as_u64()), Some(50051));
    assert!(node.prop("http_method").is_none());
    assert!(node.prop("line").is_none());

    let Some(edge) = pf.edges.iter().find(|e| e.kind == RelationshipKind::ServiceCall) else {
        panic!("expected ServiceCall edge");
    };
    assert_eq!(edge.from_id, "fn:1");
    assert_eq!(edge.to_id, "ws:es:grpc:orders.internal");
    assert_eq!(
        edge.properties
            .iter()
            .find(|(k, _)| k == "http_method")
            .and_then(|(_, v)| v.as_str()),
        Some("RPC")
    );
    assert_eq!(
        edge.properties
            .iter()
            .find(|(k, _)| k == "line")
            .and_then(|(_, v)| v.as_u64()),
        Some(42)
    );
}
