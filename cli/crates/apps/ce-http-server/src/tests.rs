use crate::http::{parse_query_string, percent_decode};
use crate::routes::{ServerContext, dispatch_http};
use crate::websocket::compute_accept_key;
use std::collections::HashMap;
use std::path::PathBuf;

#[test]
fn rfc6455_websocket_accept_key_matches_spec_vector() {
    // Official RFC 6455 Section 1.3 test vector.
    assert_eq!(
        compute_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
        "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
    );
}

#[test]
fn query_string_and_percent_decoding_work() {
    let q = parse_query_string("view=service-flow&scope=Order%20Service&includeLibraries=true");
    assert_eq!(q.get("view").map(String::as_str), Some("service-flow"));
    assert_eq!(q.get("scope").map(String::as_str), Some("Order Service"));
    assert_eq!(q.get("includeLibraries").map(String::as_str), Some("true"));
    assert_eq!(percent_decode("a+b%2Fc"), "a b/c");
}

#[test]
fn root_metadata_route_returns_expected_contract() {
    let ctx = ServerContext {
        workspace_root: PathBuf::from("/workspace/sample-repo"),
        db_path: None,
        version: "2.0.0".to_owned(),
        parsers: std::sync::Arc::new(ce_parser_sdk::ParserRegistry::new()),
    };
    let req = crate::http::HttpRequest {
        method: "GET".to_owned(),
        path: "/".to_owned(),
        query: HashMap::new(),
        query_multi: HashMap::new(),
        headers: HashMap::new(),
        body: Vec::new(),
    };
    let resp = dispatch_http(&req, &ctx);
    assert_eq!(resp.status, 200);
    let val: serde_json::Value =
        serde_json::from_slice(&resp.body).expect("valid JSON response body");
    assert_eq!(val["service"], "CodeExplorer API Server");
    assert_eq!(val["wsEndpoint"], "/ws");
    assert_eq!(val["version"], "2.0.0");
}
