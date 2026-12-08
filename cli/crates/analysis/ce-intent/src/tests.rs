use super::*;
use ce_ontology::{NodeKind, RelationshipKind};
use ce_storage::GraphStore;
use std::path::Path;

#[test]
fn tokenizer_extracts_identifiers_keywords_and_intents() {
    let parsed = parse_task_query(
        "Fix stale auth_token cache bug in `OrderService.CreateOrder` SQL endpoint",
    );
    assert!(parsed.exact_identifiers.iter().any(|s| s == "OrderService.CreateOrder"));
    assert!(parsed.exact_identifiers.iter().any(|s| s == "auth_token"));
    assert!(parsed.keywords.iter().any(|k| k == "order"));
    assert!(parsed.keywords.iter().any(|k| k == "token"));
    assert!(parsed.keywords.iter().any(|k| k == "cache"));
    assert!(parsed.intents.contains(&IntentCategory::BugFix));
    assert!(parsed.intents.contains(&IntentCategory::Security));
    assert!(parsed.intents.contains(&IntentCategory::Database));
    assert!(parsed.intents.contains(&IntentCategory::Api));
}

#[test]
fn split_identifier_handles_camel_pascal_and_snake() {
    assert_eq!(
        split_identifier_tokens("SqliteQueryRunner"),
        vec!["sqlite", "query", "runner"]
    );
    assert_eq!(
        split_identifier_tokens("HTMLParser_v2"),
        vec!["html", "parser", "v2"]
    );
    assert_eq!(
        split_identifier_tokens("get_task_context"),
        vec!["get", "task", "context"]
    );
}

#[test]
fn empty_task_returns_invalid_query_error() {
    let store = GraphStore::open_in_memory().expect("open in-memory store");
    let err = get_task_context_for_query(&store, "   ").unwrap_err();
    assert!(matches!(err, IntentError::InvalidQuery(_)));
}

#[test]
fn get_task_context_on_seeded_in_memory_graph() {
    let store = GraphStore::open_in_memory().expect("create in-memory graph.db");
    let proj_kind = NodeKind::Service.id();
    let type_kind = NodeKind::Type.id();
    let fn_kind = NodeKind::Function.id();
    let tbl_kind = NodeKind::Table.id();
    let ep_kind = NodeKind::Endpoint.id();
    let contains = RelationshipKind::Contains.id();
    let has_method = RelationshipKind::HasMethod.id();
    let calls = RelationshipKind::Calls.id();
    let writes_to = RelationshipKind::WritesTo.id();

    store
        .seed_test_sql(&format!(
            "INSERT INTO nodes (nid, id, kind, name, path, file_path, properties) VALUES
               (1, 'svc:orders', {proj_kind}, 'OrdersService', 'src/OrdersService', 'src/OrdersService', jsonb('{{\"domain\":\"Commerce\"}}')),
               (2, 'type:OrderService', {type_kind}, 'OrderService', 'src/OrdersService/OrderService.cs', 'src/OrdersService/OrderService.cs', jsonb('{{\"start_line\":10}}')),
               (3, 'fn:CreateOrder', {fn_kind}, 'CreateOrder', 'src/OrdersService/OrderService.cs', 'src/OrdersService/OrderService.cs', jsonb('{{\"start_line\":25}}')),
               (4, 'fn:ValidateInventory', {fn_kind}, 'ValidateInventory', 'src/OrdersService/InventoryChecker.cs', 'src/OrdersService/InventoryChecker.cs', jsonb('{{\"start_line\":12}}')),
               (5, 'tbl:orders', {tbl_kind}, 'orders', 'db/schema.sql', 'db/schema.sql', jsonb('{{}}')),
               (6, 'ep:post_orders', {ep_kind}, 'POST /api/orders', 'src/OrdersService/OrdersController.cs', 'src/OrdersService/OrdersController.cs', jsonb('{{\"route_template\":\"/api/orders\"}}'));
             INSERT INTO edges (from_id, to_id, kind, properties) VALUES
               (1, 2, {contains}, jsonb('{{}}')),
               (1, 3, {contains}, jsonb('{{}}')),
               (2, 3, {has_method}, jsonb('{{}}')),
               (3, 4, {calls}, jsonb('{{}}')),
               (3, 5, {writes_to}, jsonb('{{}}'));
             INSERT INTO intents (file_path, workspace_id, file_id, content_hash, last_modified_utc, domain, layer, intent_summary) VALUES
               ('src/OrdersService/OrderService.cs', 'ws1', 'f1', 'abc', '2026-01-01', 'Commerce', 'Application', 'Handles order creation and inventory validation');"
        ))
        .expect("seed graph");

    let bundle = get_task_context_for_query(
        &store,
        "Fix bug in OrderService CreateOrder writing to orders table",
    )
    .expect("get_task_context");

    assert!(
        bundle.symbols.iter().any(|s| s.name == "CreateOrder"),
        "expected CreateOrder in symbols: {:?}",
        bundle.symbols
    );
    assert!(
        bundle.symbols.iter().any(|s| s.name == "OrderService"),
        "expected OrderService in symbols: {:?}",
        bundle.symbols
    );
    assert!(
        bundle
            .files
            .iter()
            .any(|f| f.file_path == "src/OrdersService/OrderService.cs"
                && f.domain.as_deref() == Some("Commerce")),
        "expected OrderService.cs with Commerce domain in files: {:?}",
        bundle.files
    );
    assert!(
        bundle
            .architecture_clusters
            .iter()
            .any(|c| c.name == "OrdersService"),
        "expected OrdersService cluster: {:?}",
        bundle.architecture_clusters
    );
    assert!(
        bundle
            .call_neighborhood
            .iter()
            .any(|e| e.from_name == "CreateOrder" && e.to_name == "ValidateInventory"),
        "expected CALLS edge CreateOrder -> ValidateInventory: {:?}",
        bundle.call_neighborhood
    );
    assert!(
        bundle.data_entities.iter().any(|d| d.name == "orders"),
        "expected orders table in data_entities: {:?}",
        bundle.data_entities
    );

    // Also exercise ServiceGraphExplorer on the seeded graph.
    let explorer = ServiceGraphExplorer::new(&store);
    let surface = explorer
        .get_service_surface("OrdersService")
        .expect("service surface");
    assert!(surface.endpoints.iter().any(|e| e == "POST /api/orders"));
}

#[test]
fn get_task_context_live_graph_db_smoke() {
    let live_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../.codeexplorer/graph.db");
    if !live_path.exists() {
        return;
    }
    let store = GraphStore::open_read_only(&live_path).expect("open live graph.db read-only");
    let bundle = get_task_context_for_query(
        &store,
        "Debug GraphStore cypher execution and SQLite schema version",
    )
    .expect("live get_task_context");

    assert!(
        !bundle.symbols.is_empty(),
        "expected live symbols for GraphStore query"
    );
    assert!(
        !bundle.files.is_empty(),
        "expected live files for GraphStore query"
    );
    assert!(
        !bundle.architecture_clusters.is_empty(),
        "expected live clusters for GraphStore query"
    );
}
