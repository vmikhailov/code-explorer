//! Verifies strict monotonic layer isolation (`--max-layer 1..=5`) and `ScanProfile` projection.

#[path = "fixtures/harness.rs"]
mod harness;

use std::collections::BTreeMap;

use ce_indexing::{IndexOptions, IndexerV2, ScanProfile};
use ce_ontology::{NodeKind, OntologyLayer, RelationshipKind};
use ce_storage::GraphStore;

#[test]
fn max_layer_strictly_bounds_all_persisted_nodes() {
    let ws = harness::TempWorkspace::new("layers");
    harness::seed_sample_workspace(&ws);
    let (parsers, semantics) = harness::build_registries();
    let indexer = IndexerV2::new(&parsers, &semantics);

    for layer in [
        OntologyLayer::L1,
        OntologyLayer::L2,
        OntologyLayer::L3,
        OntologyLayer::L4,
        OntologyLayer::L5,
    ] {
        let db = ws.db_path(&format!("layer-{}.db", layer.as_u8()));
        let opts = IndexOptions::new(&ws.root, &db)
            .with_clear(true)
            .with_gitignore(false)
            .with_max_layer(layer);
        let stats = indexer.scan(&opts).expect("scan succeeds");
        assert!(stats.nodes_written > 0);

        let store = GraphStore::open_read_only(&db).expect("open db");
        let rows = store
            .execute_sql("SELECT DISTINCT kind FROM nodes", &BTreeMap::new())
            .expect("query kinds")
            .rows;
        for row in rows {
            let kind_id = row[0].as_i64().expect("integer kind") as i32;
            let kind = NodeKind::from_id(kind_id).expect("known NodeKind");
            assert!(
                kind.layer() <= layer,
                "NodeKind::{kind:?} (layer {:?}) leaked into --max-layer {layer:?}",
                kind.layer()
            );
        }
    }
}

#[test]
fn scan_profile_arch_omits_fine_grained_ast_nodes_without_losing_l5_edges() {
    let ws = harness::TempWorkspace::new("profiles");
    harness::seed_sample_workspace(&ws);
    let (parsers, semantics) = harness::build_registries();
    let indexer = IndexerV2::new(&parsers, &semantics);

    let full_db = ws.db_path("full.db");
    let arch_db = ws.db_path("arch.db");

    indexer
        .scan(
            &IndexOptions::new(&ws.root, &full_db)
                .with_clear(true)
                .with_gitignore(false)
                .with_profile(ScanProfile::Full),
        )
        .expect("full scan");
    indexer
        .scan(
            &IndexOptions::new(&ws.root, &arch_db)
                .with_clear(true)
                .with_gitignore(false)
                .with_profile(ScanProfile::Arch),
        )
        .expect("arch scan");

    let arch_store = GraphStore::open_read_only(&arch_db).expect("open arch db");
    let fine_count: i64 = arch_store
        .execute_sql(
            &format!(
                "SELECT COUNT(*) FROM nodes WHERE kind IN ({}, {}, {})",
                NodeKind::Scope.id(),
                NodeKind::CallLiteral.id(),
                NodeKind::CallArgument.id()
            ),
            &BTreeMap::new(),
        )
        .expect("count fine")
        .rows[0][0]
        .as_i64()
        .expect("fine count i64");
    assert_eq!(fine_count, 0, "Arch profile must omit Scope/CallLiteral/CallArgument");

    // Effective loop depth computed from Scope in-memory MUST still be preserved on `SaveOrder`!
    let full_store = GraphStore::open_read_only(&full_db).expect("open full db");
    let full_depth = full_store
        .execute_sql(
            "SELECT json_extract(properties, '$.effective_loop_depth') FROM nodes WHERE id LIKE '%:OrderService.SaveOrder'",
            &BTreeMap::new(),
        )
        .expect("full depth")
        .rows[0][0]
        .as_i64()
        .expect("full depth i64");
    let arch_depth = arch_store
        .execute_sql(
            "SELECT json_extract(properties, '$.effective_loop_depth') FROM nodes WHERE id LIKE '%:OrderService.SaveOrder'",
            &BTreeMap::new(),
        )
        .expect("arch depth")
        .rows[0][0]
        .as_i64()
        .expect("arch depth i64");
    assert!(full_depth >= 1, "caller loop depth should propagate into SaveOrder");
    assert_eq!(full_depth, arch_depth);
}

#[test]
fn max_layer_l3_resolves_cross_file_calls_without_leaking_l4_nodes() {
    let ws = harness::TempWorkspace::new("l3_cross_file_calls");
    harness::seed_sample_workspace(&ws);

    let (parsers, semantics) = harness::build_registries();
    let indexer = IndexerV2::new(&parsers, &semantics);
    let db = ws.db_path("l3-arch.db");
    let opts = IndexOptions::new(&ws.root, &db)
        .with_clear(true)
        .with_gitignore(false)
        .with_max_layer(OntologyLayer::L3)
        .with_profile(ScanProfile::Arch);
    indexer.scan(&opts).expect("L3 arch scan succeeds");

    let count_calls = |db_path: &std::path::Path| -> i64 {
        let store = GraphStore::open_read_only(db_path).expect("open db");
        store
            .execute_sql(
                &format!(
                    "SELECT COUNT(*) FROM edges e \
                     JOIN nodes s ON s.nid = e.from_id \
                     JOIN nodes t ON t.nid = e.to_id \
                     WHERE e.kind = {} AND s.name = 'GetOrder' AND t.name = 'SaveOrder'",
                    RelationshipKind::Calls.id()
                ),
                &BTreeMap::new(),
            )
            .expect("query calls")
            .rows[0][0]
            .as_i64()
            .expect("count i64")
    };
    assert!(
        count_calls(&db) >= 1,
        "L3 arch cold scan must resolve cross-project CALLS edge GetOrder -> SaveOrder"
    );

    // Strictly enforce L3 boundary: no L4/L5 nodes may leak.
    let store = GraphStore::open_read_only(&db).expect("open db");
    for row in store
        .execute_sql("SELECT DISTINCT kind FROM nodes", &BTreeMap::new())
        .expect("query kinds")
        .rows
    {
        let kind_id = row[0].as_i64().expect("integer kind") as i32;
        let kind = NodeKind::from_id(kind_id).expect("known NodeKind");
        assert!(
            kind.layer() <= OntologyLayer::L3,
            "NodeKind::{kind:?} leaked into --max-layer 3"
        );
    }
    drop(store);

    // Incremental L3 arch update on dirty caller file must also resolve cross-project calls.
    ws.write(
        "Api/OrdersController.dcs",
        "ns Demo.Api\n\
         const ORDERS_URL = \"/v1/orders/42\"\n\
         type OrdersController @Route(\"/orders\") @Authorize\n\
           fn async GetOrder(svc: OrderService) @HttpGet(\"/{id}\") loop\n\
             call svc.SaveOrder(item)\n\
             call bus.EmitEvent(\"orders.fetched.v2\")\n\
           end\n\
         end\n",
    );
    let incr_opts = IndexOptions::new(&ws.root, &db)
        .with_clear(false)
        .with_gitignore(false)
        .with_max_layer(OntologyLayer::L3)
        .with_profile(ScanProfile::Arch);
    indexer.scan(&incr_opts).expect("L3 arch incremental scan succeeds");
    assert!(
        count_calls(&db) >= 1,
        "L3 arch incremental scan must keep cross-project CALLS edge GetOrder -> SaveOrder"
    );
}
