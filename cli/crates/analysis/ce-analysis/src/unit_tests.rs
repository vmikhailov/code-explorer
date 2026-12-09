use super::helpers::*;
use super::models::*;

#[test]
fn layer_classification_is_case_insensitive() {
    assert_eq!(classify_project_layer("CodeExplorer.Tests", ""), "Tests");
    assert_eq!(classify_project_layer("CodeExplorer.Core", ""), "Core / Domain");
    assert_eq!(classify_project_layer("CodeExplorer.Server", ""), "Services / Backend");
    assert_eq!(
        classify_project_layer("CodeExplorer.Storage", "infra/db"),
        "Infrastructure / Data"
    );
    assert_eq!(classify_project_layer("CodeExplorer.CLI", ""), "UI / Presentation");
    assert_eq!(classify_project_layer("SomethingElse", "src/misc"), "Other");
}

#[test]
fn build_dependency_detection() {
    assert!(is_build_dependency("jest", "Package", ""));
    assert!(is_build_dependency("@types/node", "Package", ""));
    assert!(is_build_dependency("xunit", "Package", "test"));
    assert!(!is_build_dependency("serde", "Package", "runtime"));
    assert!(!is_build_dependency("build", "Project", ""));
}

#[test]
fn helpers_format_and_match() {
    assert_eq!(format_location("src\\Foo.cs", 42), "src/Foo.cs:42");
    assert_eq!(format_location("src/Foo.cs", 0), "src/Foo.cs");
    assert!(path_matches_changed("cli/src/Core/Foo.cs", "Core/Foo.cs"));
    assert!(!path_matches_changed("cli/src/Core/BarFoo.cs", "Foo.cs"));
    assert_eq!(
        extract_class_name_from_symbol("ws:1:CodeExplorer.Core.OrderService.Submit"),
        Some("OrderService".to_string())
    );
    assert_eq!(classify_risk_level(0, 0), "NONE");
    assert_eq!(classify_risk_level(3, 1), "LOW");
    assert_eq!(classify_risk_level(10, 1), "MEDIUM");
    assert_eq!(classify_risk_level(30, 5), "HIGH");
}

#[test]
fn report_serializes_to_yaml_and_json() {
    let report = FindSymbolReport {
        query: "GraphStore".to_string(),
        total_matches: 1,
        matches: vec![SymbolResult {
            kind: "Type".to_string(),
            name: "GraphStore".to_string(),
            full_name: "ce_storage::GraphStore".to_string(),
            file_path: "crates/ce-storage/src/lib.rs".to_string(),
            start_line: 10,
            end_line: 50,
            project: "ce-storage".to_string(),
            score: 1.0,
        }],
    };
    let yaml = to_yaml(&report).expect("yaml");
    assert!(yaml.contains("GraphStore"));
    let json = to_json(&report).expect("json");
    assert!(json.contains("\"GraphStore\""));
}

#[test]
fn identifier_vector_encoder_ranks_exact_subtokens_and_acronyms() {
    use super::service::{
        encode_identifier_vector, tokenize_identifier, vector_cosine_similarity,
    };

    assert_eq!(
        tokenize_identifier("CreateOrderCommandHandler"),
        vec!["create", "order", "command", "handler"]
    );
    assert_eq!(
        tokenize_identifier("HTTPServer_v2"),
        vec!["http", "server", "v2"]
    );

    let target = encode_identifier_vector("CreateOrderCommandHandler");
    let exact = encode_identifier_vector("CreateOrderCommandHandler");
    let subtokens = encode_identifier_vector("create_order_handler");
    let acronym = encode_identifier_vector("coch");
    let unrelated = encode_identifier_vector("DatabaseMigrationRunner");

    assert!(vector_cosine_similarity(&exact, &target) > 0.99);
    assert!(vector_cosine_similarity(&subtokens, &target) > 0.45);
    assert!(vector_cosine_similarity(&acronym, &target) > 0.25);
    assert!(
        vector_cosine_similarity(&subtokens, &target)
            > vector_cosine_similarity(&unrelated, &target)
    );
}
